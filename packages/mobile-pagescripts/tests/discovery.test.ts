import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { DISCOVER_SITE_SCRIPT } from "../src/discovery.ts";

const url = "https://docs.example.org/guide";
const template = "https://docs.example.org/search?term={searchTerms}&amp;lang={language?}";
const valid = `<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
  <ShortName>Docs</ShortName>
  <Url type="application/json" template="https://docs.example.org/other?q={searchTerms}"/>
  <Url type="text/html" template="${template}"/>
</OpenSearchDescription>`;

async function discover(xml: string, href = "/open.xml", desktop = false, moved = false) {
  const dom = new JSDOM(`<head><link rel="search" type="application/opensearchdescription+xml" href="${href}"></head>`, { url, runScripts: "outside-only" });
  const posts: unknown[] = [];
  const requests: string[] = [];
  Object.assign(dom.window, {
    TextDecoder,
    post: (...args: unknown[]) => posts.push(JSON.parse(JSON.stringify(args))),
    fetch: async (input: string, options: RequestInit) => {
      requests.push(input);
      assert.equal(options.credentials, "omit");
      assert.equal(options.redirect, "error");
      assert.equal(options.mode, "same-origin");
      assert.equal(options.referrerPolicy, "no-referrer");
      if (moved) dom.window.history.pushState({}, "", "/other");
      return new Response(xml);
    },
  });
  try {
    const script = desktop ? DISCOVER_SITE_SCRIPT.replace("desktopSiteSearch = false", "desktopSiteSearch = true") : DISCOVER_SITE_SCRIPT;
    await vm.runInContext(script, dom.getInternalVMContext());
    return { posts, requests };
  } finally {
    dom.window.close();
  }
}

test("a documentation site advertises one HTML GET search on both bridges", async () => {
  const message = { type: "siteSearch", url, name: "Docs", template: "https://docs.example.org/search?term={searchTerms}&lang=" };
  const { requests, posts } = await discover(valid);
  assert.deepEqual(requests, ["https://docs.example.org/open.xml"]);
  assert.deepEqual(posts, [[message]]);
  const fallback = valid.replace("application/json", "text/html").replace("other?q=", "other?unsupported={required}&amp;q=");
  assert.deepEqual((await discover(fallback)).posts, [[message]]);
  assert.deepEqual((await discover(valid, "/open.xml", true)).posts, [["result", JSON.stringify(message)]]);
});

test("foreign, credentialed and insecure discovery links cause no request", async () => {
  for (const link of ["https://tracker.example.org/open.xml", "https://user@docs.example.org/open.xml", "http://docs.example.org/open.xml"]) {
    assert.deepEqual((await discover(valid, link)).requests, []);
  }
});

test("malformed, oversized, non-GET and stale descriptions are ignored", async () => {
  for (const xml of [
    valid.slice(0, -8),
    "<!DOCTYPE OpenSearchDescription>" + valid,
    valid.replace("text/html", 'text/html" method="POST'),
    valid.replaceAll("{searchTerms}", "no-marker"),
    valid.replaceAll("docs.example.org", "attacker.example.org"),
    valid + " ".repeat(32768),
  ])
    assert.deepEqual((await discover(xml)).posts, []);
  assert.deepEqual((await discover(valid, "/open.xml", false, true)).posts, []);
  assert.deepEqual((await discover("<invalid/>", "/open.xml", true)).posts, [["result", "null"]]);
});
