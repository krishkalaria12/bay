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
bay computer display status
```
