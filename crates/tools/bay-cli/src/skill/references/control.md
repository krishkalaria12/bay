# Bay Native Control, Events, Hooks & Computer Use Reference

## Control Socket (`<2 ms`)

```sh
bay methods
bay methods --area tabs
bay call hello
bay call workspace.get
bay tabs
bay groups
bay spaces
bay windows
bay commands
bay history --limit 25
bay bookmarks
bay downloads
bay config get
bay theme
bay apply '[{"op":"tabs.open","params":{"url":"https://example.com"}}]'
```

In `bay apply`, use `$0.id` to read the first result’s ID or `$1.tab.id` to read a nested field in the second result.
Only a whole value like `$0.id` is a reference. Use `$$0.id` for the literal text `$0.id`. A bare `$5` stays literal.

## Per-Site Notes

```sh
bay notes list
bay notes set example.com "Use / to search"
bay notes get example.com
bay notes clear example.com
```

## Live Lifecycle Events & Persistent Hooks

```sh
bay events --list
bay events --event 'tab.*' --once
bay hooks list
bay hooks install --dry-run
```

## Native Desktop Computer Use

```sh
bay computer doctor
bay computer permissions
bay computer list-tools
bay computer describe list_apps
bay computer call list_apps
bay computer mcp-config
```

`x` and `y` are screen points. Give `scroll` a negative `dy` to go down.

macOS needs Accessibility and Screen Recording. Windows and Linux need the desktop driver:

```sh
# About 18 MB from GitHub, checked by SHA-256
bay computer setup
# Once more on GNOME or KDE with Wayland
bay computer setup --desktop-helper
```

On Windows and Linux:

- Prefer elements to points. `accessibility_tree` gives each one an `element`; pass it to `click` or `type_text`. If the window changed since, the call fails: read the tree again.
- `list_windows` gives each window a `window` number. Pass it to `accessibility_tree` or `screenshot`. A window screenshot also returns its `position`: add that to a point in the picture.
- `effect` says whether the driver saw the result (`confirmed`) or only sent the input (`unconfirmed`). Take a screenshot when it matters.
- GNOME asks the user to allow Remote Interaction the first time. On Sway and similar desktops, typing works only with an `element`.
- Apps that run as administrator on Windows can't be controlled.

On Linux, an isolated display keeps your work away from the user's windows, pointer and keyboard. It needs `xvfb` and `openbox`:

```sh
bay computer display on
bay computer display run gedit &
bay computer --isolated call list_windows
bay computer display off
```
