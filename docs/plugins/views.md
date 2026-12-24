# Native views and window layouts

Install [Focus dashboard](dashboard/) from Settings › Extensions & Apps › Plugins, then run **Show Focus Dashboard**.
Use Tab to move between controls. Type a task and press Enter to add it. Use **Close** to unmount
the dashboard. To change the source, edit [main.tsx](dashboard/main.tsx), run
`bay plugins build docs/plugins/dashboard` and install the resulting `dist` folder.

[Orbit](orbit/) is a complete window replacement you can install from its folder.
Open two web pages in a regular window, then run **Open Orbit** or press **Ctrl + Alt + Shift + O**.
Use **Overview** for a native workspace, **Compare** for a live split and **Layout…** for a quick
picker. **Notebook** docks beside Bay’s normal interface. **Exit Orbit** restores the regular layout.
A split belongs to the browser and stays in place until you choose **Unsplit**.

## Where a view appears

Grant `ui.append` or `ui.replace` with a named scope of `left`, `right`, `top` or `bottom`.
For example, with the dashboard's `right` grant, a command can show its own close button.

```tsx
bay.commands.on("show", async () => {
  await bay.ui.mount({
    slot: "right",
    mode: "append",
    view: <button action={() => bay.ui.unmount({ slot: "right" })}>Close</button>,
  });
});
```

Each plugin has one contribution per window and slot. Mounting again replaces that tree.
Window IDs can pin a request to the current public window. A mismatched window rejects the call.
The host retains up to eight contributions per window slot and sixteen across a plugin's windows.
A replacement wins over appends. Ties go to the first plugin ID in lexical order. With no
replacement, appends share space in that order. Open the inspector under Settings › Extensions & Apps › Plugins to
see conflicts or mute a named contribution across windows. Muting persists across restarts.

The version 1 protocol accepts a tree of up to 1,024 nodes with depth up to 16 and at most
512 children per container. The transport's message limit also applies. Use stable, unique
keys for controls that move. Lists render visible rows. Markdown supports a static subset.
Images are bounded inline PNGs. The host draws canvas shapes and animations. It validates
the complete tree before swapping it in, then checks the current generation, window, slot,
action ID and event value before dispatch. Closing a window releases its controls.

Keep an input’s key stable while its siblings change. For repeated entry, use
`<input key="draft" label="New note" clearOnSubmit action={add} />`. This clears the field
on valid submission before the handler runs and retains keyboard focus. Leave the flag off
when you need to keep the draft until an asynchronous save succeeds.

Use `bay.ui.onDisposed(({ windowId, slot }) => { /* drop local state */ })` for browser-initiated
disposal such as closing a window. The return value unsubscribes the handler. Clean up directly
when your code calls `unmount`.

## Style a native view

Rows, columns, text, markdown, buttons and browser items (tabs, tiles, folders, groups and hover
cards) accept a `style` object. A root row or column fills
the area below Bay's recovery controls. Wrap other controls in a styled layout to group them.

```tsx
<row style={{ background: "#182133", foreground: "#ECF2FF", padding: 16, radius: 12, align: "center", justify: "between" }}>
  <text style={{ fontSize: 18, bold: true }}>Reading list</text>
  <button style={{ background: "#81E2BE", foreground: "#152820" }} action={refresh}>Refresh</button>
</row>
```

| Property | Accepted value |
| --- | --- |
| `background`, `foreground` | Opaque `#RRGGBB`. Pair them to preserve contrast in both themes. |
| `padding`, `gap`, `radius` | 0–32 |
| `fontSize` | 10–48 |
| `width`, `height` | 1–1000 |
| `bold`, `grow` | Boolean. Use `grow: true` to share the remaining space with flexible siblings. |
| `align` | `"start"` or `"center"` across the layout axis |
| `justify` | `"between"` or `"center"` along the layout axis |

Lengths use whole logical pixels. Use `gap`, `align` and `justify` on flex containers. A
text node's explicit `foreground` takes precedence over its theme color. Unknown fields or
out-of-range values reject the whole replacement and leave the previous view in place.

## Commands, prompts and shortcuts

Use a named `shortcuts` grant and call
`await bay.ui.shortcut({ name: "ctrl-alt-shift-d", command: "show" })`.
Use a lowercase ASCII letter and a command declared in the manifest. The first eligible
plugin ID wins a conflict. Shortcuts apply in the registering window.

Grant `ui.dialog` separately for each of `notify`, `dialog` and `quickPick`.
Notifications allow one message every two seconds. A user action can request a confirmation
or a list of up to 40 choices. The call returns a request ID. Register `bay.ui.onResult`
to receive `{ id, value }` after the turn finishes. Confirmations return a boolean and
picks return a string or null. A response carries no new user activation.

## Whole windows

Only `ui.replace` with the named scope `root` can replace the window. Bay keeps a restore
control and reserves **Ctrl + Alt + Shift + Esc** to enter Plugin Safe Mode. The first root
arms a 15-second startup guard. An interruption during that period starts the next session
in Safe Mode. Disable the suspect plugin before resuming. A failed root action stops its
owner. Another eligible replacement can take over, otherwise Bay displays its normal layout.

[The tiling example](tiling/) shows how to present an existing split, stack panes and add
an HTTPS frame. A live tab needs a separate `viewport` grant. Embedded content needs an
`embed` origin. A layout supports up to three distinct surfaces. Browser prompts, page
crashes and fullscreen take priority. The browser owns tab lifetime and split state.

See the [SDK types](../../packages/plugin-sdk/runtime.d.ts) for supported fields and events.

## Desktop regression check

From the repository root, build the GPUI app and run
`node scripts/gpui/test-plugin-views.mjs "target/gpui/Bay GPUI.app"`.
The optional second argument is the path to the Bay CLI. The check starts a hidden
build with its own temporary profile and a loopback page. It seeds approvals only
for its test packages. It exercises keyboard navigation, the accessibility tree,
two tiled windows, conflicting replacements, script and style activation, disable,
failure recovery and restart. A failed run prints the scratch directory for inspection.


## Run the plugin suite and capture Orbit

From the repository root on macOS, build the CLI and development app with the matching Chromium
framework. Then run these commands.

```sh
cargo build -p bay-cli
scripts/gpui/build-app.sh --out "$PWD/target/gpui"
node scripts/gpui/test-plugins.mjs "target/gpui/Bay GPUI.app"
```

For screenshots alone, run `node scripts/gpui/showcase-plugins.mjs "target/gpui/Bay GPUI.app"`.
The script uses an isolated profile, the native install review and three local Atlas pages.
It writes window PNGs to `target/plugin-gallery`. macOS must allow window capture.
The full suite also runs installation, reload, recovery, browser, resource and v1 checks.
Its process fixture approves only `/bin/cat` in the temporary profile. It uses local sockets
and disposable secret storage. It does not change the system clipboard or personal keychain.
