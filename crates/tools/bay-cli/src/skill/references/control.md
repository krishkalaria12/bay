# Bay Native Control, Events, Hooks & Computer Use Reference

## Pairing on macOS

Terminal control starts off. Turn on “Let the bay command control Bay” in Settings › Extensions & Apps. In a trusted shell, run the following command.

```sh
bay pair
```

In Terminal clients, compare the twelve characters with the code in the terminal. Choose Deny for an unexpected request. Requests expire in two minutes. Approve each client separately. Bay opens a shell after approval. The shell and programs it starts inherit a socket containing the credential. Run `exit` when finished. To limit access to one program and its descendants, use `bay pair -- program args`. Programs that close inherited descriptors lose access. Remove a client in Settings to revoke its key. Removing a Control key disconnects all DevTools sessions, and the remaining approved clients can reconnect. Turning control off or quitting Bay revokes all keys, including those held by background jobs. Pair again after restarting Bay.

- Read allows listed desktop queries, including tab URLs, bookmarks, settings, history and event subscriptions.
- Control additionally allows mutations, commands, userscript publication, plugin operations and DevTools access to signed-in web pages. Page automation, including a read through DevTools, requires Control.

For a separate profile set `BAY_DATA_DIR` before pairing. An installed MCP server returns a pairing code on its first tool call. Have the user approve the matching code, then retry the call. Restart the MCP server to pair again after Bay restarts or the request expires. An explicit development debugging port or WebSocket is independent of this feature. Existing offline profile tools and direct access to files under your account are outside this permission system.

## Control Socket (`<2 ms`)

```sh
bay methods
bay methods --area tabs
bay call ping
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
