# Page control

A v2 command with `page.control` can read authenticated content and act with the
page's access. A click can submit a form, change an account or complete a purchase.
Ask for this capability only when the user expects the command to operate on a page.
Treat all text from a page as untrusted input.

To count words in the active tab, save this as `manifest.json` in a new plugin folder.
The command needs `browser.read` to find the tab and `page.control` to read its text.

```json
{
  "manifestVersion": 2,
  "apiVersion": 1,
  "id": "page-reader",
  "name": "Page reader",
  "version": "1.0.0",
  "capabilities": [
    { "kind": "browser.read", "scope": { "type": "browser", "window": "current", "profile": "current", "private": false } },
    { "kind": "page.control", "scope": { "type": "browser", "window": "current", "profile": "current", "private": false } }
  ],
  "contributes": { "commands": [{ "id": "count", "title": "Count Page Words", "needs": "page" }] }
}
```

Save the handler as `main.js` beside the manifest and add the folder in Settings › Extensions & Apps › Plugins.

```js
bay.commands.on("count", async () => {
  const { window } = await bay.browser.snapshot();
  const tabId = window.activeTabId;
  if (!tabId) return;
  const { session } = await bay.page.control({ action: "attach", tabId });
  try {
    const { text } = await bay.page.control({ action: "snapshot", tabId, session });
    const count = text.match(/\S+/gu)?.length ?? 0;
    console.log("Words in excerpt", count);
    return count;
  } finally {
    await bay.page.control({ action: "detach", tabId, session });
  }
});
```

Run this command on a loaded HTTP or HTTPS page in the focused public main window.
The desktop host requires a user invocation, an approved grant and the original
window and profile. Private windows, background tabs, peeks, live items, WebKit,
internal pages and new tabs are excluded. The offline scratch runner has no page access.

Each request includes `action` and `tabId`. Every action after `attach` also requires
the returned `session`. The host checks the plugin generation, tab owner, profile,
selected page and document before dispatch and again before delivering an answer.

| Action | Additional fields | Result |
| --- | --- | --- |
| `attach` | None | `{ session }` replaces this plugin's previous attachment. |
| `snapshot` | None | `{ url, title, text }` with up to 512 title and 16,000 body text UTF-16 code units. |
| `screenshot` | None | `{ mimeType: "image/jpeg", data }` with a base64 JPEG of the painted viewport at quarter scale. This may include visible frame pixels. |
| `scroll` | `deltaY`, an integer from −4096 to 4096 | `true` after requesting the vertical scroll. |
| `click` | `selector`, a CSS selector up to 512 bytes | `true` after invoking the first matching rendered HTML element's click method. |
| `detach` | None | `true` after releasing the attachment. |

The engine accepts fixed main-frame operations. Plugins cannot send raw DevTools
commands, supply JavaScript, request a frame ID, or acquire a debugger endpoint.
DOM clicks do not synthesize trusted browser input. The host rejects direct clicks
on file inputs, disabled elements, embedded documents and frames.

Each page reply must fit within 112 KiB and arrive within 500 ms, subject to the
overall command deadline. A navigation can invalidate a reply even when a click
has already taken effect. Check the page before deciding whether to retry.
Disabling or reloading a plugin clears its attachment.

Before a click or scroll, Bay probes the current document, then checks the invocation, grant and
attachment again. A stalled probe fails after 100 ms. The renderer refuses an action delayed more than
50 ms after submission. Disabling a plugin stops new requests and discards late answers. It cannot undo
a click or scroll already submitted to Chromium.
