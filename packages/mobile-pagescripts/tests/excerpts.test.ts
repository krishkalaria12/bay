import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { COMPARISON_LINKS_SCRIPT, READER_HIGHLIGHTS_SCRIPT } from "../src/excerpts.ts";
import { CLOSE_READER_SCRIPT, DEFAULT_READER, openReaderScript, updateReaderScript } from "../src/reader.ts";

function fixture(html: string) {
  const dom = new JSDOM(html, { url: "https://news.example.com/story", runScripts: "outside-only" });
  const { window } = dom;
  const jumps: Element[] = [];
  Object.defineProperties(window.Element.prototype, {
    getClientRects: { value: () => [{}] },
    scrollIntoView: {
      value() {
        jumps.push(this);
      },
    },
  });
  const run = (script: string) => JSON.parse(vm.runInContext(`JSON.stringify((() => { ${script} })())`, dom.getInternalVMContext()));
  return { window, jumps, run };
}

function reader() {
  const f = fixture("<p>Outside Reader</p>");
  const state = {
    main: null as HTMLElement | null,
    Readability: class {
      parse() {
        return { title: "Article", length: 500, content: "<p>Same sentence.</p><p>Middle.</p><p>Same sentence.</p>" };
      }
    },
  };
  Object.defineProperty(f.window, Symbol.for("bay.reader"), { value: state });
  const collect = () => f.run(READER_HIGHLIGHTS_SCRIPT);
  const jump = (token: string, index: number) => f.run(withArgs(READER_HIGHLIGHTS_SCRIPT, { token, index }));
  assert.equal(collect(), null);
  f.run(openReaderScript(DEFAULT_READER));
  return { ...f, state, collect, jump };
}

test("Reader keeps exact paragraph identity and focus across a font change", () => {
  const f = reader();
  const { title, paragraphs, token } = f.collect();
  assert.equal(title, "Article");
  assert.deepEqual(paragraphs, ["Same sentence.", "Middle.", "Same sentence."]);
  f.run(updateReaderScript({ ...DEFAULT_READER, size: 28 }));
  assert.equal(f.jump(token, 2), true);
  const last = f.state.main!.querySelector("div p:last-child");
  assert.equal(f.jumps[0], last);
  assert.equal((f.state.main!.getRootNode() as ShadowRoot).activeElement, last);
});

test("replaced or edited paragraphs, refreshed references, navigation and closed Reader fail safely", () => {
  const f = reader();
  const { token } = f.collect();
  const p = f.state.main!.querySelector("div p")!;
  p.replaceWith(p.cloneNode(true));
  assert.equal(f.jump(token, 0), false);
  f.state.main!.querySelector("div p:last-child")!.textContent = "Edited";
  assert.equal(f.jump(token, 2), false);
  const next = f.collect();
  assert.equal(f.jump(token, 1), false);
  f.window.history.pushState({}, "", "/new");
  assert.equal(f.jump(next.token, 1), false);
  assert.equal(f.collect(), null, "a different URL cannot reuse the old Reader article");
  f.run(openReaderScript(DEFAULT_READER));
  const final = f.collect();
  f.run(CLOSE_READER_SCRIPT);
  assert.equal(f.jump(final.token, 1), false);
  f.run(openReaderScript(DEFAULT_READER));
  assert.equal(f.jump(final.token, 1), false);
  assert.equal(f.jumps.length, 0);
});

test("source discovery only returns distinct visible direct links and stays bounded", () => {
  const f = fixture(`<nav><a href="/menu">Menu</a></nav><a href="#part">Here</a>
    <a href="/a#part">First</a><a href="/a">Duplicate</a><a href="/login?secret=1">Session</a>
    <a href="javascript:alert(0)">Bad</a><a download href="/file">Download</a><a hidden href="/hidden">Hidden</a>
    <a href="https://news.example.org/b">Second</a>`);
  assert.deepEqual(f.run(COMPARISON_LINKS_SCRIPT), ["https://news.example.com/a", "https://news.example.org/b"]);
  f.window.document.body.innerHTML = Array.from({ length: 500 }, (_, i) => `<a href="/${i}">Link</a>`).join("");
  assert.equal(f.run(COMPARISON_LINKS_SCRIPT).length, 128);
});

test("confirmation belongs to one document and validates the displayed URLs at request time", () => {
  const html = '<main><a href="/a">First</a><a href="/b">Second</a><a href="/c">Third</a></main>';
  const f = fixture(html);
  const discover = (token: string) => f.run(withArgs(COMPARISON_LINKS_SCRIPT, { token }));
  const selected = discover("first").slice(0, 2);
  const check = withArgs(COMPARISON_LINKS_SCRIPT, { token: "first", selected });
  assert.equal(f.run(check), true);
  assert.equal(fixture(html).run(check), false, "same address but different document");
  f.window.document.querySelector("a:last-child")!.remove();
  assert.equal(f.run(check), true, "unselected links can change");
  const link = f.window.document.querySelector("a")!;
  link.href = "/replacement";
  assert.equal(f.run(check), false);
  link.href = "/a";
  f.window.history.pushState({}, "", "/other");
  assert.equal(f.run(check), false);
  f.window.history.replaceState({}, "", "/story");
  discover("newer");
  assert.equal(f.run(check), false, "a later chooser supersedes an older one");
});

test("Reader titles never split a surrogate pair", () => {
  const f = reader();
  for (const n of [238, 239, 240]) {
    const prefix = "a".repeat(n);
    Object.assign(f.state, { title: prefix + "😀" });
    assert.equal(f.collect().title, prefix + (n === 238 ? "😀" : ""));
  }
});

test("Reader repairs lone surrogates from page content", () => {
  const f = reader();
  Object.assign(f.state, { title: "a\ud800b\udfff" });
  assert.equal(f.collect().title, "a�b�");
});
