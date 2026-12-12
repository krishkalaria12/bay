# Offline plugin releases

Build the signer from the reviewed checkout. On a machine with the locked Cargo dependencies cached, use the following command.

```sh
cargo build --locked --offline -p bay-plugins --example plugin-release
```

Use the resulting binary directly on the offline signing machine. Keep the Ed25519 seed in a private directory outside both the repository and the plugin tree. It must contain exactly 32 raw bytes. On Unix use mode 0600 and a single hard link. On Windows restrict access to the signing identity. Keep temporary files and staging folders private.

## Establish publisher identity

A publisher administrator can derive the public key once using the reviewed signer.

```sh
signer=target/debug/examples/plugin-release
"$signer" public-key /offline/bay.seed > /offline/candidate.pub
```

Confirm the result through an independent channel. Have a maintainer review the publisher slug, key and allowed plugin IDs before pinning the public key in the application. A supplied package cannot establish trust in a new key. Revocation or rotation requires a reviewed update to the trust configuration. Retain or retire earlier keys according to the revocation policy.

The checked-in catalog was generated with a one-time fixture key. Its seed was discarded. The fixture demonstrates offline verification and cannot sign subsequent updates. Before distributing production updates, replace the fixture pin and both releases in one reviewed change using a controlled offline key.

## Sign one plugin

Choose a new output directory. The following example targets all desktops. The version after the requirement is the version against which the signer checks compatibility.

```sh
"$signer" sign /offline/bay.seed /offline/reviewed-bay.pub bay \
  docs/plugins/dashboard /offline/dashboard-release '>=0.1.0' 0.1.0 \
  macos,windows,linux https://plugins.example.org/dashboard/1.0.0/dashboard.bayplugin
```

The signer requires the seed to match the supplied public pin. It verifies the signature and compatibility for each target, extracts the payload into temporary storage, and compares the extracted package to the source. It writes the payload before the signed metadata. Publish payloads to immutable URLs first, and make metadata available only after verifying the published bytes. Approval of new access remains a separate user decision.

## Build the embedded catalog

The catalog builder requires Python 3.10 or newer. It signs the checked-in dashboard and tiling examples, including their source and supporting files. The output path must be new. The script never modifies the application's pins or installed plugins.

```sh
python3 scripts/plugins/catalog.py "$signer" /offline/bay.seed /offline/reviewed-bay.pub /offline/new-catalog
```

Run the same command with a second output path and compare the directories byte for byte. Identical source files, signing seed, signer and metadata yield identical output. Review the full bundle before copying the five public artifacts to `packages/plugin-catalog/`. Preserve the exact bytes and use LF for the plugin sources. Verify the checked-in catalog against those sources with the following commands.

```sh
cargo test --locked --offline -p bay-plugins --test catalog
cargo test --locked --offline -p bay-plugins --example plugin-release
python3 scripts/plugins/test_catalog.py
```

## Rotate or revoke a publisher key

For a planned rotation, independently verify the new public key and add it alongside the old one in
`KEYS` in [plugin_catalog.rs](../../crates/app/bay-runtime/src/plugin_catalog.rs). Ship that trust
update before publishing releases signed with the new seed. Keep the publisher and plugin IDs stable,
advance each plugin version, and replace bundled metadata and payloads together. Retire the old pin
when the supported builds have migrated.

For a compromised key, stop publishing with it. Mark the old pin `revoked: true`, replace affected
bundled artifacts with reviewed builds signed under a fresh pin and ship the updated application.
Revocation takes precedence over duplicate active pins. It blocks future verification on updated
clients. Existing approved installations can still start offline. Disable or remove affected copies
and review them separately. Older clients retain their previous trust configuration until upgraded.

## Test release and reload behavior

Run `cargo test -p bay-runtime plugin_catalog` to exercise the signed download and approval
paths with a simulated HTTP transport. The tests use a separate key, check the requested
endpoints, and reject incompatible metadata before requesting a payload. Production builds
only use the pinned catalog keys.

For a macOS development build, run the following from the repository root. Use a Chromium
framework built with the matching terminal control changes.

```sh
cargo build -p bay-cli
node scripts/gpui/test-plugin-distribution.mjs "target/gpui/Bay GPUI.app/Contents/MacOS/bay"
```

The test creates an isolated profile under `target`. It checks folder consent, catalog
conflicts, rejected updates, offline restart and repeated saves with an active timer and view.
It checks that each old host exits and an unrelated plugin keeps its original process.
A passing run removes the profile. A failed run prints the profile path for inspection.
