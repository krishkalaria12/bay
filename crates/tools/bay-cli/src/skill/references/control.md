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
