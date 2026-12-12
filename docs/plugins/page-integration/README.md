# Page integration

Install this directory as a v2 plugin in a public window. Review the exact origin, execution world, extension manifest, script and style, then enable it. Once diagnostics show **Page integration active**, load or reload <https://example.com>. The heading gains a green underline. Other hosts, ports, subframes and private tabs are outside this registration. Chromium’s unpacked installer enables extension developer mode for this profile. Disabling the plugin leaves this profile setting in place. Managed profiles can block installation.

## Registration and grants

Call `await bay.integrations.register(...)` once during startup. It resolves to `true` after staging. Installation runs after startup succeeds and reports its status in the inspector. The integration covers new top-level documents in public windows of the startup profile. Use one canonical origin including any non-default port. Wildcards are unsupported.

This example translates [a content-only MV3 manifest](extension/manifest.json). It accepts one top-level `document_idle` contribution matching the declared scheme and host with `/*`. Chromium omits ports in match patterns, so the isolated gate and service worker also check the full origin. The worker pins injection to the verified document ID. Extra extension permissions, background scripts, web-accessible resources and additional manifest keys are rejected.

To use the assets directly, remove the `page.extension` grant and replace [main.js](main.js) with

```js
await bay.integrations.register({
  origin: "https://example.com",
  world: "ISOLATED",
  script: "extension/highlight.js",
  style: "extension/highlight.css",
});
```

A direct registration can omit either asset. Each named script or style needs its own plugin-root-relative grant. Nested manifest paths resolve against that manifest's directory. Up to 16 distinct UTF-8 assets are supported, each at most 1 MiB. The host copies only bytes from the approved package digest into generated filenames.

## Lifetime

Prefer `ISOLATED`. A separately approved `MAIN` script shares the website's JavaScript environment and the site can observe and alter its behavior. Both worlds can read and change the DOM. Neither receives the plugin's Bay API. No page messages are forwarded to the host.

A host-generated Chromium worker requests a fresh signature from a session-only loopback endpoint before each injection. The endpoint checks the extension origin, session and live approval. It accepts only a random challenge and dispatches no commands. Without a live host session, a persistent extension cannot authorize a new injection.

Disable or reload revokes the session before asking Chromium to disable the extension. Bay keeps the unpacked path stable per plugin and profile and never uninstalls the wrapper during disable or rollback. Reload already modified pages to clear applied styles and script effects. Actions already taken by a script cannot be undone by revocation.
