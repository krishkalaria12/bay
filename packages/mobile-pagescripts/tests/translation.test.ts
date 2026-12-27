import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { TRANSLATE_PAGE_SCRIPT } from "../src/translation.ts";

function article(html: string) {
  const dom = new JSDOM('<html lang="fr"><body>' + html + "</body></html>", { runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  const messages: unknown[] = [];
  const frames = new Set<FrameRequestCallback>();
  Object.assign(window, {
    post: (message: unknown) => messages.push(structuredClone(message)),
    requestAnimationFrame: (run: FrameRequestCallback) => frames.add(run).size,
    cancelAnimationFrame: () => frames.clear(),
  });
  Object.assign(window.Element.prototype, {
    getClientRects() {
      return this.closest(".invisible") ? [] : [{}];
    },
    getBoundingClientRect() {
      const top = this.closest(".below") ? 1000 : 20;
      return { top, bottom: top + 10, left: 0, right: 120 };
    },
  });
  const flush = async () => {
    await Promise.resolve();
    for (const run of frames) run(0);
    frames.clear();
  };
  const run = (op: string, values?: string[], sequence = 1, id = "article", url = "", hintOnly = false) => {
    const source = withArgs(TRANSLATE_PAGE_SCRIPT, { op, id, sequence, values: values ?? null, url, hintOnly });
    return JSON.parse(vm.runInContext(`JSON.stringify((() => { ${source} })())`, dom.getInternalVMContext()));
  };
  return { window, document, run, flush, messages };
}

test("visible text goes first and literal translated text leaves links, fields and inline markup intact", async () => {
  const { document, run, flush, messages } = article(`
    <p class="below">Fin</p>
    <article>  Bonjour <a href="/a"><b>monde</b></a> ! <input value="initial"><textarea>secret</textarea>
    <code>secret</code><pre>secret</pre><kbd>secret</kbd><select><option>secret</option></select>
    <div contenteditable><em>secret</em></div><span role="textbox">secret</span>
    <div translate="no"><i>secret</i></div><span class="notranslate">secret</span>
    <div hidden>secret</div><span class="invisible">secret</span><script>secret</script></article>`);
  const original = document.body.innerHTML;
  const link = document.querySelector("a")!;
  const field = document.querySelector("input")!;
  field.value = "unsaved";
  assert.deepEqual(run("probe"), { language: "fr", sample: "Fin Bonjour monde" });
  const first = run("batch");
  assert.deepEqual(first.texts, ["Bonjour", "monde"]);
  assert.deepEqual(run("batch"), first);
  assert.deepEqual(run("batch", ["Hello", "<em>world</em>"]).texts, ["Fin"]);
  assert.equal(link, document.querySelector("a"));
  assert.equal(link.innerHTML, "<b>&lt;em&gt;world&lt;/em&gt;</b>");
  assert.equal(document.querySelector("article")!.firstChild!.nodeValue, "  Hello ");
  assert.deepEqual(run("batch", ["End"], 2).texts, []);
  await flush();
  assert.deepEqual(messages, []);
  assert.equal(run("restore"), true);
  assert.equal(document.body.innerHTML, original);
  assert.equal(field.value, "unsaved");
});

test("new content wakes idle translation, stale replies and undo never overwrite site edits", async () => {
  const { document, run, flush, messages } = article("<article>Un</article>");
  const page = document.querySelector("article")!;
  run("probe");
  run("batch");
  page.firstChild!.nodeValue = "Deux";
  assert.deepEqual(run("batch", ["One"]).texts, []);
  page.append("Trois");
  await flush();
  assert.deepEqual(messages, [{ type: "translationReady" }]);
  const next = run("batch");
  assert.deepEqual(next.texts, ["Deux", "Trois"]);
  run("batch", ["Two", "Three"], next.sequence);
  page.firstChild!.nodeValue = "Quatre";
  run("restore");
  await flush();
  assert.equal(page.textContent, "QuatreTrois");
  assert.equal(messages.length, 1);
  assert.equal(run("batch", ["stale"], next.sequence), null);
});

test("navigation, exclusions and a new run invalidate outstanding batches", () => {
  const { window, document, run } = article("<p>Salut</p><p>Bonjour</p>");
  run("probe");
  run("batch");
  document.querySelector("p")!.setAttribute("contenteditable", "true");
  run("batch", ["Hi", "Hello"]);
  assert.equal(document.body.textContent, "SalutHello");
  run("probe", [], 1, "replacement");
  assert.equal(run("restore"), null);
  assert.equal(document.body.textContent, "SalutBonjour");
  run("batch", [], 1, "replacement");
  run("batch", ["Hello"], 1, "replacement");
  window.dispatchEvent(new window.Event("pagehide"));
  assert.equal(document.body.textContent, "SalutBonjour");
  assert.equal(run("batch", [], 1, "replacement"), null);
});

test("bounded batches keep long paragraphs whole, preserve whitespace and tolerate a repeated reply", () => {
  const original = "  " + "bonjour le monde ".repeat(1500) + "\t";
  const { document, run } = article("<p>" + original + "</p>");
  run("probe");
  let batch = run("batch");
  let count = 0;
  while (batch.texts.length) {
    assert.equal(document.body.textContent, original);
    assert.ok(batch.texts[0].length <= 4096);
    const reply = [batch.texts[0].toUpperCase()];
    const sequence = batch.sequence;
    batch = run("batch", reply, sequence);
    if (batch.texts.length) assert.deepEqual(run("batch", reply, sequence), batch);
    assert.ok(++count < 10);
  }
  assert.ok(count > 1);
  assert.equal(document.body.textContent, original.toUpperCase());
  run("restore");
  assert.equal(document.body.textContent, original);
});

test("translation follows newly visible content and releases nodes that become excluded", async () => {
  const { document, run, flush, messages } = article('<p class="invisible">Caché</p><p>Test</p>');
  run("probe");
  run("batch");
  run("batch", ["Translated"]);
  const [hidden, shown] = document.querySelectorAll("p");
  hidden!.className = "";
  shown!.setAttribute("translate", "no");
  await flush();
  assert.equal(shown!.textContent, "Test");
  assert.equal(messages.length, 1);
  assert.deepEqual(run("batch").texts, ["Caché"]);
  run("restore");
});

test("Reader and the underlying document have independent original text", () => {
  const { document, window, run } = article("<p>Underlying page</p>");
  const host = document.createElement("bay-reader");
  const main = document.createElement("main");
  main.textContent = "Article";
  host.attachShadow({ mode: "closed" }).append(main);
  document.documentElement.append(host);
  Object.defineProperty(window, Symbol.for("bay.reader"), { value: { main } });
  run("probe");
  assert.deepEqual(run("batch").texts, ["Article"]);
  run("batch", ["Story"]);
  assert.equal(main.textContent, "Story");
  assert.equal(document.body.textContent, "Underlying page");
  run("restore");
  assert.equal(main.textContent, "Article");
});

test("a hint-only probe reads no sample and a delayed probe cannot revert a different page", () => {
  const { document, run } = article("<p>Bonjour</p>");
  assert.deepEqual(run("probe", [], 1, "article", "about:blank", true), { language: "fr", sample: "" });
  run("batch");
  run("batch", ["Hello"]);
  assert.equal(run("probe", [], 1, "old", "https://old.example/"), null);
  assert.equal(document.body.textContent, "Hello");
  assert.equal(run("restore"), true);
  assert.equal(document.body.textContent, "Bonjour");
});

test("a route change rejects pending provider text before the native navigation report", () => {
  const { document, window, run } = article("<p>Bonjour</p>");
  run("probe");
  const batch = run("batch");
  window.location.hash = "new-route";
  assert.equal(run("batch", ["Hello"], batch.sequence), null);
  assert.equal(document.body.textContent, "Bonjour");
  assert.equal(run("restore"), true);
});

test("invalid operations cannot consume outstanding translations", () => {
  const { run, document } = article("<p>Bonjour</p>");
  run("probe");
  const pending = run("batch");
  assert.equal(run("restroe", ["Hello"]), null);
  assert.equal(run("batch", ["Hello"], 1, "stale"), null);
  assert.deepEqual(run("batch", ["Hello"], 2), pending);
  assert.deepEqual(run("batch", ["Hello", "extra"]), pending);
  assert.equal(document.body.textContent, "Bonjour");
  assert.equal(run("restore"), true);
  assert.equal(run("batch", ["Hello"]), null);
  assert.equal(document.body.textContent, "Bonjour");
});
