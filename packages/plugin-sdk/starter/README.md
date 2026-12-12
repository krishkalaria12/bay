# Your Bay plugin

Edit `main.ts` and `manifest.json`, then rebuild and test the contents of `dist`.

```sh
bay plugins build
bay plugins check dist
bay plugins test dist --command hello --input '"Ada"'
```

The example registers a palette command and increments a counter in private storage.
Each test creates a fresh disposable profile. The desktop keeps the counter between calls.
To type-check with TypeScript installed, run `tsc -p .`. The compiler also supports native
TSX controls in `main.tsx`. Rename the entry if you switch, as `main.ts` takes precedence.

## API reference

- [Desktop API](sdk/runtime.d.ts) describes the `bay` global, callback arguments and results.
- [Manifest types](sdk/index.d.ts) and [JSON schema](sdk/manifest.schema.json) describe plugin metadata.
- [Method catalog](sdk/host-methods.json) lists the grants checked for each privileged call.
- `bay.commands.on(id, handler)` registers a handler for an ID declared in `contributes.commands`.
  Only commands with a matching named `cli.command` grant and no page requirement are exported.
  CLI calls supply `{ source: "cli", input }`. Return a JSON value or a promise of one.
- `bay.storage.get({ key })` reads a private value or returns null. `bay.storage.set({ key, value })`
  writes a JSON value. Neither call requires an extra grant.

## Desktop

Enable local command control in Bay. Run `bay plugins dev dist` to request development access,
approve the folder in Bay, then rebuild after edits. Run `bay plugins list` to see the status.
Invoke your command with `bay plugins run your-id:hello --input '"Ada"'`, substituting your
manifest ID. To request an installed copy, use `bay plugins install dist`. Review access in
Bay before approving. Distribute only the checked `dist` folder. Its map includes source text.
