import assert from "node:assert/strict";
import test from "node:test";
import { JSDOM } from "jsdom";
import { MARKDOWN_DOCUMENT_SCRIPT } from "../src/markdownDocument.ts";

function response(text: string, type = "text/plain", url = "https://private.example/team/Manual.MD?signature=abc") {
  const dom = new JSDOM("<body><pre></pre></body>", { url, runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  Object.defineProperty(document, "contentType", { value: type });
  document.querySelector("pre")!.textContent = text;
  const show = () => window.Function("args", MARKDOWN_DOCUMENT_SCRIPT)({ contents: "Inhalt" });
  return { dom, document, show };
}

test("the signed-in response is used once, including repeated headings, code and relative links", () => {
  const source = "# Top\n## A\n[Next](next.md)\n~~~html\n# no heading\n<img src=x>\n~~~\n## A\n- **one**\n- `two`";
  const { dom, document, show } = response(source);
  let requests = 0;
  dom.window.fetch = () => {
    requests++;
    throw new Error("no refetch");
  };
  dom.window.XMLHttpRequest.prototype.open = () => {
    requests++;
    throw new Error("no refetch");
  };
  assert.equal(show(), true);
  assert.equal(show(), false);
  assert.equal(requests, 0);
  assert.equal(document.querySelector("summary")?.textContent, "Inhalt");
  const jumps = [...document.querySelectorAll("details button")];
  assert.deepEqual(
    jumps.map((b) => b.textContent),
    ["Top", "A", "A (2)"],
  );
  assert.equal(jumps[2].style.paddingInlineStart, "1em");
  const target = document.querySelectorAll("h2")[1];
  let jumped = false;
  target.scrollIntoView = () => {
    jumped = true;
  };
  jumps[2].click();
  assert.ok(jumped);
  assert.equal(document.activeElement, target);
  assert.equal(document.querySelector("pre code")?.textContent, "# no heading\n<img src=x>");
  assert.equal(document.querySelector("a")?.href, "https://private.example/team/next.md");
  assert.equal(document.querySelector("li strong")?.textContent, "one");
  assert.equal(document.querySelector("li code")?.textContent, "two");
  assert.equal(dom.window.eval('document[Symbol.for("bay.markdownDocument")]'), source);
  dom.window.close();
});

test("HTML, images, handlers and active or privileged links stay inert on extensionless Markdown responses", () => {
  const { dom, document, show } = response(
    [
      "Title",
      "=====",
      "<script>bad()</script><img onerror=bad() src=https://bad.example>",
      "<iframe srcdoc=x></iframe><svg onload=bad()><style>body{display:none}</style>",
      "![image](https://bad.example) [bad](JaVaScRiPt:evil) [data](data:text/html,x)",
      "[local](file:///etc/hosts) [private](bay://settings) [bad](https://user:secret@example.org)",
      "[safe](https://example.org)",
    ].join("\n"),
    "text/markdown",
    "https://private.example/doc",
  );
  assert.ok(show());
  assert.equal(document.querySelector("h1")?.textContent, "Title");
  assert.equal(document.querySelectorAll("img,iframe,script,svg,form,body style,[onerror],[onload],[contenteditable],textarea").length, 0);
  assert.match(document.body.textContent!, /<script>bad/);
  assert.deepEqual(
    [...document.links].map((l) => l.href),
    ["https://example.org/"],
  );
  assert.equal(document.querySelector("a")?.rel, "noreferrer noopener");
  dom.window.close();
});

test("a .md suffix never reinterprets HTML, other text, or oversized documents", () => {
  for (const [url, mime, source] of [
    ["https://example.org/login.md", "text/html", "# login"],
    ["https://example.org/a?file=x.md", "text/plain", "# other"],
    ["https://example.org/a.md", "text/plain", "#".repeat(1000001)],
    ["https://example.org/a.md", "text/plain", "- a\n".repeat(20001)],
    ["https://example.org/a.md", "text/plain", "`a` ".repeat(31000)],
  ]) {
    const { dom, document, show } = response(source, mime, url);
    assert.equal(show(), false);
    assert.equal(document.querySelector("pre")?.textContent, source);
    dom.window.close();
  }
});

test("empty outlines stay hidden and a local preview never grants a file link", () => {
  const { dom, document, show } = response("Local [file](next.md)", "text/plain", "file:///tmp/a.markdown");
  assert.ok(show());
  assert.equal(document.querySelector("details,a"), null);
  dom.window.close();
});

test("fragment links jump in place, even in local documents", () => {
  const { dom, document, show } = response("[Section](#on-disk)\n\n# On disk", "text/x-markdown", "file:///tmp/file.md");
  assert.ok(show());
  let scrolled = false;
  document.querySelector("h1")!.scrollIntoView = () => {
    scrolled = true;
  };
  document.querySelector("a")!.click();
  assert.ok(scrolled);
  assert.equal(dom.window.location.href, "file:///tmp/file.md");
  dom.window.close();
});

test("the renderer declines frames, complex documents and non-text viewers without replacing them", () => {
  const { dom, document, show } = response("**a** ".repeat(8000) + "\n" + ("**b** ".repeat(8000) + "\n").repeat(3));
  assert.equal(show(), false);
  assert.equal(document.querySelector("main"), null);
  document.body.innerHTML = "<pre># Markdown</pre><iframe></iframe>";
  assert.equal(show(), false);
  const frame = dom.window.frames[0];
  frame.document.body.textContent = "# Nested";
  Object.defineProperty(frame.document, "contentType", { value: "text/markdown" });
  assert.equal(frame.Function("args", MARKDOWN_DOCUMENT_SCRIPT)({ contents: "Contents" }), false);
  assert.equal(frame.document.body.textContent, "# Nested");
  dom.window.close();
});

test("normalized and numbered heading fragments never replace earlier targets", () => {
  const { dom, document, show } = response("# Hello!\n# Hello-1\n# Hello\n[First](#hello) [Number](#hello-1) [Last](#hello-2)");
  assert.ok(show());
  const reached: string[] = [];
  for (const h of document.querySelectorAll("h1")) h.scrollIntoView = () => reached.push(h.textContent!);
  for (const link of document.links) link.click();
  assert.deepEqual(reached, ["Hello!", "Hello-1", "Hello"]);
  dom.window.close();
});
