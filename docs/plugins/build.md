# Build a desktop plugin

Put a v2 `manifest.json` alongside `main.ts`, `main.tsx` or `main.js`. The manifest's `main`
names the **compiled JavaScript**, defaulting to `main.js`. For example, save the following manifest
in a folder named `demo`.

```json
{
  "manifestVersion": 2,
  "apiVersion": 1,
  "id": "demo",
  "name": "Demo",
  "version": "1.0.0",
  "capabilities": []
}
```

Save this as `demo/main.ts`.

```ts
const answer: number = 6 * 7;
console.log("Answer", answer);
```

Build and test the generated package.

```sh
bay plugins build demo
bay plugins check demo/dist
bay plugins test demo/dist
```

The last command should log `Answer 42`. It runs without desktop APIs. To use desktop features,
declare the relevant capabilities, register handlers with `bay` and add the generated `dist`
folder in Bay. Review the requested permissions before approving it.

## Inputs and output

The compiler looks for `main.ts`, `main.tsx`, then `main.js`. Override that choice with
`bay plugins build demo --entry src/plugin.ts`. Static relative imports must stay inside
the entry's directory, including after symlink resolution. Put asynchronous work inside a
function or handler. The module bundler uses synchronous wrappers and has no package resolver.
By default, JSX compiles to `bay.ui.element` and fragments become columns. See the
[focus dashboard](dashboard/main.tsx) for controls, function components and callbacks.
Existing local JSX runtimes can opt in with `/** @jsxImportSource ./render */` and
`render/jsx-runtime.ts`, or `/** @jsxRuntime classic */` and `/** @jsx render */` for a
local factory.

The compiler also copies the files named by `page.script`, `page.style` and `page.extension`
grants. Use paths relative to the plugin folder, including for scripts and styles referenced
by a nested extension manifest. For example, a manifest at `page/manifest.json` may list
`theme.css` and the corresponding `page.style` grant names `page/theme.css`. Symlinks, paths
under `dist` and collisions with generated files fail the build.

The build stages and checks the manifest, script and adjacent source map before replacing
previously generated output. If `dist` contains manual changes or unrelated files, move it
aside first. The hidden `.bay-build` file identifies intact build output and stays behind
when the package is installed.

**Source maps include the original imported source text.** Keep secrets out of plugin source.
The bundle uses relative module names. The build excludes unrelated assets and refuses compiled
scripts larger than 1 MiB.

## Type checking

Include [the SDK declarations](../../packages/plugin-sdk/index.d.ts) in your TypeScript project,
or use a triple-slash reference to that file. The compiler strips types. Run TypeScript separately
to check types. For example, from the repository root run

```sh
pnpm exec tsc --strict --noEmit --target es2022 --module nodenext packages/plugin-sdk/index.d.ts demo/main.ts
```

The [runtime types](../../packages/plugin-sdk/runtime.d.ts) describe the desktop `bay` global.
A type declaration never grants permission. Check the [method catalog](../../packages/plugin-sdk/host-methods.json)
for method availability and capability scopes.
