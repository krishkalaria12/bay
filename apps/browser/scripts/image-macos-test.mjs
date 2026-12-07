import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

if (process.platform !== "darwin") {
  console.log("macOS image checks require AppKit; skipped on this platform");
  process.exit(0);
}

const imageDirectory = new URL("../../../node_modules/expo-image/ios/", import.meta.url);
const readImageSource = (name) => readFileSync(new URL(name, imageDirectory), "utf8");
const withoutExpoImport = (source) => source.replace("import ExpoModulesCore", "");
const utilities = readImageSource("ImageUtils.swift");
const imageView = readImageSource("ImageView.swift");
const lifecycleStart = imageView.indexOf("  public override var bounds: CGRect {");
const lifecycleEnd = imageView.indexOf("  public required init(", lifecycleStart);

assert(lifecycleStart >= 0 && lifecycleEnd > lifecycleStart, "Expo Image lifecycle boundaries changed");

const between = (start, end) => {
  const from = utilities.indexOf(start);
  const to = utilities.indexOf(end, from);
  assert(from >= 0 && to > from, "Expo Image helper boundaries changed; update the native test extraction");

  return utilities.slice(from, to);
};

// Compile the installed helpers and layout callbacks, including their macOS branches. The fixture replaces
// Expo's record-conversion types and image loading, keeping AppKit geometry and bitmap drawing real.
const fixture = readFileSync(new URL("./image-macos-fixture.swift", import.meta.url), "utf8");
const [support, checks] = fixture.split("// IMAGE_IMPLEMENTATION");

assert(checks, "Native image fixture is missing its implementation marker");

const source = [
  support,
  readImageSource("ImagePlatform.swift"),
  readImageSource("Blurhash.swift"),
  readImageSource("Thumbhash.swift"),
  withoutExpoImport(readImageSource("ContentFit.swift")),
  withoutExpoImport(readImageSource("ContentPosition.swift")),
  between("func idealSize(", "/**\n The image source that fits best"),
  between("extension CGSize {", "func makeNSError("),
  `class ImageLayoutProbe: NSView {
    var reloads = 0
    let imageView = NSImageView(frame: .zero)
    func reload() {
      reloads += 1
      imageView.frame = bounds
    }
    ${imageView.slice(lifecycleStart, lifecycleEnd)}
  }`,
  checks,
].join("\n");

const directory = mkdtempSync(join(tmpdir(), "bay-image-macos-"));

try {
  const swiftFile = join(directory, "main.swift");
  const executable = join(directory, "image-checks");
  writeFileSync(swiftFile, source);
  execFileSync("xcrun", ["swiftc", swiftFile, "-o", executable], { stdio: "inherit" });
  execFileSync(executable, { stdio: "inherit" });
} finally {
  rmSync(directory, { recursive: true, force: true });
}
