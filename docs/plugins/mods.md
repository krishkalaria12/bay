# Mods

A mod changes how Bay draws its own sidebar. It is a plugin package without a script: one `manifest.json` that picks from
a short list of styles. It has no process, page or bridge, and can't see tabs or pages.

Bay comes with four, all off until you apply one: [Active Stripe](mods/active-stripe/manifest.json),
[Ghost Tabs](mods/ghost-tabs/manifest.json), [Big Essentials](mods/big-essentials/manifest.json) and
[Square Tabs](mods/square-tabs/manifest.json). Find them in Settings › Extensions & Apps › Plugins under **Mods**.

Use a [view](views.md) to add an interface of your own, [page integration](page-integration/) to restyle websites and a
v1 `themes` contribution to offer colors for a space.

## Write one

Put this in a folder of its own as `manifest.json`:

```json
{
  "manifestVersion": 2,
  "apiVersion": 1,
  "kind": "mod",
  "id": "quiet-tabs",
  "name": "Quiet Tabs",
  "version": "1.0.0",
  "description": "Square rows and a stripe on the selected tab.",
  "author": "You",
  "capabilities": [],
  "contributes": {
    "styles": {
      "sidebar.tab": { "radius": 0 },
      "sidebar.tab.active": { "indicator": "stripe" }
    }
  }
}
```

Then run `bay plugins check ./quiet-tabs` and add the folder with **Add Folder…** under Mods, or with
`bay plugins install ./quiet-tabs`. `manifest.schema.json` completes the names in an editor, and the
[SDK](../../packages/plugin-sdk/README.md) exports the type `ModManifest`.

| Target | Property | Values | Changes |
| --- | --- | --- | --- |
| `sidebar.tab` | `radius` | a whole number from 0 to 12, or `"default"` | The corners of tab and folder rows, in points |
| `sidebar.tab.active` | `indicator` | `"stripe"` or `"default"` | A stripe in the accent color on the selected tab |
| `sidebar.tab.unloaded` | `tone` | `"muted"` or `"default"` | A fainter title and a gray icon on tabs that aren't loaded |
| `sidebar.essential` | `iconSize` | `"large"` or `"default"` | The icon in the pinned tiles |

- Leave a property out to say nothing about it. `"default"` asks for Bay's own look, and wins over the mods below it.
- `capabilities` is always empty. `main`, settings, commands and any other contribution are refused, and so are
  unknown names, repeated names and values outside the table.
- The folder holds `manifest.json` and nothing else. Hidden files are skipped, as for any plugin.
- A mod can't become a plugin or the other way round under the same id. Remove the old one first.
- `bay plugins dev` and `bay plugins test` are for scripts. Add the folder again to try an edit.

There are no selectors, CSS, images, fonts or expressions. The four properties are the whole format.

## Preview and apply

Choosing a mod shows it in your front regular window and nowhere else. **Original** and **Preview** switch that window
back and forth. The sheet names the source, what the mod changes and what it takes over from others. **Apply** checks
the package again, installs it, turns it on and draws it in every regular window. **Cancel**, Escape, closing Settings
and quitting discard it. Nothing is installed or saved before Apply.

A package Bay refuses, or an update that fails, leaves the installed copy, its approval and its place in the list alone.

## Order

Every property is decided on its own by the highest mod in the list that sets it and is on. A mod you add goes first, so it
looks as it did in the preview. An update keeps its place, also while the mod is off. Rows say what another mod decides,
and **Details…** shows each property's current value and where it comes from.

**Undo** takes back the last switch, move or reset while the same packages are installed. **Reset Mods** turns every mod
off and forgets the order. The mods stay installed. Plugins and themes aren't touched.

## Where mods don't apply

- Incognito windows, small windows, tabs at the top and windows whose sidebar a plugin draws keep Bay's own look.
  Settings says so when it is true of your front window.
- Hit areas, row heights, text sizes, focus rings, drag targets, badges and audio controls are the same with every mod.
- Muting is for sites that aren't in memory: never opened in this session, or asleep. The selected tab, Bay's own pages
  and new tabs are never muted, and high contrast turns muting off.
- The corner radius reaches tab and folder rows, the space's title and split rows in the sidebar. Live folder items, files,
  the copy you drag and menus keep Bay's corners.
- Mods are for the desktop apps, and one list serves all spaces and profiles on the device. It doesn't sync.

## Recovery

- [Safe Mode](../plugins.md#safe-mode) bypasses mods from the first frame, also through the keyboard shortcut and
  `BAY_PLUGIN_SAFE_MODE=1`.
- The list is `plugin-mods.json`, beside `plugins.json`. If it can't be read, Bay draws its own sidebar, keeps the file and
  the approvals, and says so in Settings. Reset Mods starts a new list.
- An installed mod whose files no longer match what you approved doesn't apply. Add it again from its source.
- The signed kill switch `mods` turns mods off for a release and leaves other plugins running. `plugins` turns off both.

## Check a change to mods

`scripts/gpui/test-plugin-mods.mjs` drives a scratch copy of the development app through all of this, with the packages
here and the ones in `packages/plugin-sdk/mod-fixtures`: Soft Focus, which overlaps two of Bay's own, and Invalid Mod,
which has to be refused.

```sh
scripts/gpui/build-app.sh
node scripts/gpui/test-plugin-mods.mjs "target/gpui/Bay GPUI.app"
```
