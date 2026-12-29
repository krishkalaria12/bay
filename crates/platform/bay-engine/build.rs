//! On macOS: compiles the app's host glue (packages/chromium/macos/*.mm) with the bridge (src/macos/bridge.mm), and
//! links Chrome's framework built with engine/nncore. `NNCORE_FRAMEWORK` names another framework than the staged one
//! (packages/chromium/scripts/stage-framework.sh writes it to target/nncore/NNCoreFramework).
//!
//! Without a framework (CI, a fresh checkout) it builds a stand-in engine that says what is missing, so the workspace
//! still checks, lints and tests.

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

const FRAMEWORK: &str = "Chromium Framework";
const SYSTEM_FRAMEWORKS: [&str; 13] = [
    "AppKit",
    "AVFoundation",
    "AuthenticationServices",
    "Carbon",
    "EventKit",
    "Foundation",
    "IOKit",
    "ImageIO",
    "QuartzCore",
    "Security",
    "ServiceManagement",
    "UniformTypeIdentifiers",
    "WebKit",
];

/// The Swift the library compiles from packages/, besides everything in swift/. Their services are registered in
/// swift/Registry.swift.
const SHARED_SWIFT: [&str; 19] = [
    "desktop/macos/AskPage.swift",
    "desktop/macos/DockTile.swift",
    "desktop/macos/DockSelectionView.swift",
    "desktop/macos/IntroMusic.swift",
    "desktop/macos/LocalFileAccess.swift",
    "desktop/macos/Notifications.swift",
    "desktop/macos/OpenURLInbox.swift",
    "desktop/macos/PageTranslation.swift",
    "desktop/macos/Scripting.swift",
    "desktop/macos/TidyNames.swift",
    "desktop/macos/TidyTabs.swift",
    "desktop/macos/Updater.swift",
    "chromium/macos/PluginPage.swift",
    "chromium/macos/WebKitContentRules.swift",
    "chromium/macos/WebKitHub.swift",
    "chromium/macos/WebKitPageScript.swift",
    "chromium/macos/WebKitTab.swift",
    "desktop/macos/WindowActivity.swift",
    "sync/macos/Core/RecoveryKitPage.swift",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=BAY_DISTRIBUTION");
    println!("cargo:rerun-if-env-changed=NNCORE_FRAMEWORK");
    println!("cargo:rerun-if-env-changed=SPARKLE_FRAMEWORK");
    println!("cargo:rustc-check-cfg=cfg(bay_engine_stub)");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let manifest =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let repo = manifest.join("../../..");

    let framework = env::var_os("NNCORE_FRAMEWORK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            repo.join(format!(
                "target/nncore/NNCoreFramework/{FRAMEWORK}.framework"
            ))
        });
    let binary = framework.join(FRAMEWORK);
    watch(&binary, "NNCORE_FRAMEWORK", &repo.join("target/nncore"));
    if !binary.exists() {
        println!(
            "cargo:warning=no NNCore framework at {}: building without the engine (packages/chromium/scripts/stage-framework.sh, or set NNCORE_FRAMEWORK)",
            framework.display()
        );
        println!("cargo:rustc-cfg=bay_engine_stub");
        return;
    }

    let glue = repo.join("packages/chromium/macos");
    let mut sources = files(&glue, "mm");
    sources.push(manifest.join("src/macos/bridge.mm"));
    sources.push(manifest.join("src/macos/shell.mm"));
    sources.push(manifest.join("src/macos/system.mm"));
    sources.push(manifest.join("src/macos/little_bay.mm"));
    sources.push(manifest.join("src/macos/capture.mm"));
    sources.push(manifest.join("src/macos/boosts.mm"));
    sources.push(manifest.join("src/macos/easel_live.mm"));
    sources.push(manifest.join("src/macos/extensions.mm"));
    sources.push(manifest.join("src/macos/media.mm"));
    sources.push(manifest.join("src/macos/site.mm"));
    sources.push(manifest.join("src/macos/prompts.mm"));
    sources.push(manifest.join("src/macos/mac.mm"));
    for file in sources
        .iter()
        .chain(&files(&glue, "h"))
        .chain(&files(&manifest.join("include"), "h"))
    {
        println!("cargo:rerun-if-changed={}", file.display());
    }

    swift(&manifest, &repo, &repo.join("packages"), &glue);

    let exceptions = repo.join("packages/desktop/macos/NNTryCatch.m");
    let isolation = repo.join("packages/desktop/macos/NNIsolation.m");
    for file in [
        exceptions.as_path(),
        &exceptions.with_extension("h"),
        isolation.as_path(),
        &isolation.with_extension("h"),
    ] {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    cc::Build::new()
        .file(&exceptions)
        .file(&isolation)
        .flag("-fobjc-arc")
        .flag("-mmacosx-version-min=14.0")
        .warnings(false)
        .compile("bay_script_exceptions");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .files(&sources)
        .include(manifest.join("include"))
        .include(env::var("OUT_DIR").expect("cargo sets OUT_DIR"))
        .include(&glue)
        .include(repo.join("engine/nncore/src/bay/core/public"))
        .include(repo.join("crates/core/bay-adblock/include"))
        .include(repo.join("crates/core/bay-lists/include"))
        .include(repo.join("crates/core/bay-plugins/include"))
        .flag("-fobjc-arc")
        .flag("-std=c++20")
        .flag("-mmacosx-version-min=14.0")
        .warnings(false);
    if env::var("PROFILE").as_deref() == Ok("debug") {
        build.define("DEBUG", "1");
    } else if env::var("BAY_DISTRIBUTION").as_deref() == Ok("1") {
        build.define("BAY_DISTRIBUTION", "1");
    }
    let sparkle = sparkle_path(&repo.join("packages"));
    if sparkle.join("Sparkle").is_file()
        && let Some(parent) = sparkle.parent()
    {
        build
            .flag("-F")
            .flag(parent.to_string_lossy().as_ref())
            .flag("-include")
            .flag("Sparkle/Sparkle.h");
    }
    build.compile("bay_engine_mac");

    if let Some(dir) = framework.parent() {
        println!("cargo:rustc-link-search=framework={}", dir.display());
    }
    println!("cargo:rustc-link-lib=framework={FRAMEWORK}");
    for system in SYSTEM_FRAMEWORKS {
        println!("cargo:rustc-link-lib=framework={system}");
    }
}

/// Reruns this script when `path` changes. Cargo reruns it on every build while a watched path is missing, so until a
/// framework is staged this watches `folder`, which it goes in. One that `variable` names is always watched itself.
fn watch(path: &Path, variable: &str, folder: &Path) {
    let staged_later =
        !path.exists() && env::var_os(variable).is_none() && fs::create_dir_all(folder).is_ok();
    let watched = if staged_later { folder } else { path };
    println!("cargo:rerun-if-changed={}", watched.display());
}

fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == extension))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn sparkle_path(packages: &Path) -> PathBuf {
    env::var_os("SPARKLE_FRAMEWORK")
        .map(PathBuf::from)
        .unwrap_or_else(|| packages.join("../target/sparkle/Sparkle.framework"))
}

/// Compiles the Swift library (swift/ and SHARED_SWIFT) and links it. The glue can call its `@objc` classes through
/// "BayMac-Swift.h".
fn swift(manifest: &Path, repo: &Path, packages: &Path, glue: &Path) {
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let bridging = manifest.join("swift/BayMac-Bridging.h");
    let page = manifest.join("include/bay_page.h");
    let mut sources = files(&manifest.join("swift"), "swift");
    sources.extend(SHARED_SWIFT.iter().map(|path| packages.join(path)));
    for file in sources.iter().chain([&bridging, &page]) {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        manifest.join("swift").display()
    );

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x86_64",
        _ => "arm64",
    };
    let profile = env::var("PROFILE").unwrap_or_default();
    let sparkle = sparkle_path(packages);
    watch(
        &sparkle,
        "SPARKLE_FRAMEWORK",
        &packages.join("../target/sparkle"),
    );
    let has_sparkle = sparkle.join("Sparkle").is_file();
    if has_sparkle {
        if let Some(parent) = sparkle.parent() {
            println!("cargo:rustc-link-search=framework={}", parent.display());
            println!("cargo:rustc-link-lib=framework=Sparkle");
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", parent.display());
        }
    } else if env::var_os("SPARKLE_FRAMEWORK").is_some() {
        panic!(
            "SPARKLE_FRAMEWORK has no Sparkle binary: {}",
            sparkle.display()
        );
    }

    // Query the SDK path once so both the Swift runtime link search and the cache key reflect the active Xcode.
    let sdk_out = Command::new("xcrun")
        .args(["--show-sdk-path"])
        .output()
        .expect("xcrun runs");
    let sdk_path = String::from_utf8_lossy(&sdk_out.stdout).trim().to_owned();

    // Content-hash cache so Cargo creating a fresh OUT_DIR (e.g. feature/profile switch) doesn't re-run
    // `swiftc -whole-module-optimization` over all Swift sources when none of their inputs changed.
    let mut hasher = DefaultHasher::new();
    arch.hash(&mut hasher);
    profile.hash(&mut hasher);
    has_sparkle.hash(&mut hasher);
    sdk_path.hash(&mut hasher);
    for file in sources
        .iter()
        .chain([&bridging, &page])
        .chain(&[
            packages.join("desktop/macos/NNTryCatch.h"),
            packages.join("desktop/macos/NNIsolation.h"),
        ])
        .chain(&files(glue, "h"))
    {
        file.file_name().and_then(|n| n.to_str()).hash(&mut hasher);
        if let Ok(bytes) = fs::read(file) {
            bytes.hash(&mut hasher);
        }
    }
    let cache_dir = repo
        .join("target/nncore/swift-cache")
        .join(format!("{:016x}", hasher.finish()));
    let cached_lib = cache_dir.join("libbay_mac_swift.a");
    let cached_hdr = cache_dir.join("BayMac-Swift.h");
    let out_lib = out.join("libbay_mac_swift.a");
    let out_hdr = out.join("BayMac-Swift.h");

    if cached_lib.is_file() && cached_hdr.is_file() {
        fs::copy(&cached_lib, &out_lib).expect("copy cached libbay_mac_swift.a");
        fs::copy(&cached_hdr, &out_hdr).expect("copy cached BayMac-Swift.h");
    } else {
        let mut compile = Command::new("xcrun");
        // swiftc leaves module files (BayMac-1.swiftmodule and the rest) in its working directory: keep them out of the
        // source tree.
        compile
            .current_dir(&out)
            .args(["swiftc", "-emit-library", "-static", "-parse-as-library"])
            .args(["-whole-module-optimization", "-swift-version", "5"])
            .args(["-module-name", "BayMac", "-suppress-warnings"])
            .args(["-target", &format!("{arch}-apple-macos14.0")])
            .arg("-import-objc-header")
            .arg(&bridging)
            .arg("-I")
            .arg(glue)
            .arg("-emit-objc-header-path")
            .arg(&out_hdr)
            .arg("-o")
            .arg(&out_lib);
        match profile.as_str() {
            "debug" => compile.args(["-Onone", "-D", "DEBUG"]),
            _ => compile.arg("-O"),
        };
        if has_sparkle && let Some(parent) = sparkle.parent() {
            compile.arg("-F").arg(parent);
        }
        let status = compile.args(&sources).status().expect("xcrun swiftc runs");
        assert!(status.success(), "the Swift library didn't compile");
        if fs::create_dir_all(&cache_dir).is_ok() {
            let _ = fs::copy(&out_lib, &cached_lib);
            let _ = fs::copy(&out_hdr, &cached_hdr);
        }
    }

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=bay_mac_swift");
    // Where the linker finds the Swift runtime the objects ask for: macOS's own, and the toolchain's back-deployment
    // archives.
    for (args, tail) in [
        (["--show-sdk-path"].as_slice(), "usr/lib/swift"),
        (["--find", "swiftc"].as_slice(), "../lib/swift/macosx"),
    ] {
        let found = Command::new("xcrun")
            .args(args)
            .output()
            .expect("xcrun runs");
        let mut path = PathBuf::from(String::from_utf8_lossy(&found.stdout).trim());
        if path.is_file() {
            path.pop();
        }
        println!(
            "cargo:rustc-link-search=native={}",
            path.join(tail).display()
        );
    }
}
