import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { CLEAR_SITE_DATA_SCRIPT } from "../src/repair.ts";

const url = "https://store.example.com/item";

function profile() {
  const dom = new JSDOM("", { url, runScripts: "outside-only" });
  const { document, localStorage, sessionStorage } = dom.window;
  localStorage.setItem("saved", "yes");
  sessionStorage.setItem("saved", "yes");
  document.cookie = "cart=test; Path=/";
  const clear = (confirmed: string) =>
    vm.runInContext(`(async () => { ${withArgs(CLEAR_SITE_DATA_SCRIPT, { url: confirmed })} })()`, dom.getInternalVMContext());
  return { clear, document, localStorage, sessionStorage, dom };
}

test("site repair refuses an address that changed while confirmation was open", async () => {
  const page = profile();
  for (const previous of ["https://store.example.com/elsewhere", "https://store.example.com.evil.com/item", "http://store.example.com/item"]) {
    assert.equal(await page.clear(previous), null);
  }
  assert.equal(page.localStorage.length, 1);
  assert.equal(page.sessionStorage.length, 1);
  assert.equal(page.document.cookie, "cart=test");
});

test("site repair clears only the page's storage partition", async () => {
  const page = profile();
  const other = profile();
  assert.equal(await page.clear(url), true);
  assert.equal(page.localStorage.length, 0);
  assert.equal(page.sessionStorage.length, 0);
  assert.equal(page.document.cookie, "");
  assert.equal(other.localStorage.length, 1);
  assert.equal(other.sessionStorage.length, 1);
  assert.equal(other.document.cookie, "cart=test");
});

test("site repair leaves server-only and parent cookies alone and reports a partial clear", async () => {
  const { dom, clear, document, sessionStorage } = profile();
  dom.cookieJar.setCookieSync("server=value; Secure; HttpOnly; Path=/", url);
  document.cookie = "shared=value; Domain=example.com; Path=/";
  assert.equal(await clear(url), false);
  assert.equal(sessionStorage.length, 0);
  assert.equal(document.cookie, "shared=value");
  assert.match(dom.cookieJar.getCookieStringSync(url), /server=value/);
});

test("site repair waits for offline cache and worker cleanup", async () => {
  const { dom, clear } = profile();
  let deleted = "";
  let unregistered = false;
  Object.defineProperty(dom.window, "caches", {
    value: {
      keys: async () => ["offline"],
      delete: async (key: string) => {
        deleted = key;
        return true;
      },
    },
  });
  Object.defineProperty(dom.window.navigator, "serviceWorker", {
    value: {
      getRegistrations: async () => [
        {
          unregister: async () => {
            unregistered = true;
            return true;
          },
        },
      ],
    },
  });
  assert.equal(await clear(url), true);
  assert.equal(deleted, "offline");
  assert.equal(unregistered, true);
});
