# Native views and window layouts

Install [Focus dashboard](dashboard/) from Settings → Plugins, then run **Show Focus Dashboard**.
Use Tab to move between controls. Type a task and press Enter to add it. Use **Close** to unmount
the dashboard. To change the source, edit [main.tsx](dashboard/main.tsx), run
`bay plugins build docs/plugins/dashboard` and install the resulting `dist` folder.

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
replacement, appends share space in that order. Open the inspector under Settings → Plugins to
see conflicts or mute a named contribution across windows. Muting persists across restarts.

The version 1 protocol accepts a tree of up to 1,024 nodes with depth up to 16 and at most
512 children per container. The transport's message limit also applies. Use stable, unique
keys for controls that move. Lists render visible rows. Markdown supports a static subset.
Images are bounded inline PNGs. The host draws canvas shapes and animations. It validates
the complete tree before swapping it in, then checks the current generation, window, slot,
action ID and event value before dispatch. Closing a window releases its controls.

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
