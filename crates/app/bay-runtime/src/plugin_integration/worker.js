// Only the generated isolated gate can request the fixed contribution.
// No external messages, web-accessible resources or page event forwarding.
const decode = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
async function authorized() {
  const { url, key } = integration.auth;
  const nonce = crypto.randomUUID().replaceAll("-", "");
  const signal = AbortSignal.timeout(1500);
  const response = await fetch(url + nonce, {
    method: "POST",
    credentials: "omit",
    redirect: "error",
    signal,
  });
  if (!response.ok) return false;
  const verifier = await crypto.subtle.importKey("raw", decode(key), "Ed25519", false, ["verify"]);
  const valid = await crypto.subtle.verify("Ed25519", verifier, decode(await response.text()), new TextEncoder().encode(nonce));
  return valid && !signal.aborted;
}

async function activate(sender) {
  const { scripts, styles, world, origin } = integration;
  if (
    sender.id !== chrome.runtime.id ||
    sender.frameId !== 0 ||
    !sender.documentId ||
    sender.tab?.incognito !== false ||
    !Number.isInteger(sender.tab.id) ||
    sender.tab.id < 0 ||
    sender.origin !== origin ||
    new URL(sender.url).origin !== origin
  )
    return;
  // Pin the document across the asynchronous check, even if its tab navigates.
  const target = { tabId: sender.tab.id, documentIds: [sender.documentId] };
  if (styles.length && (await authorized())) {
    await chrome.scripting.insertCSS({ target, files: styles });
  }
  if (scripts.length && (await authorized())) {
    await chrome.scripting.executeScript({ target, world, files: scripts });
  }
}

chrome.runtime.onMessage.addListener((message, sender, done) => {
  if (message !== "activate") return false;
  activate(sender).then(
    () => done(),
    () => done(),
  );
  return true;
});
