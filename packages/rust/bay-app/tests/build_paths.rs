//! The same cached build-script executable must work after its original checkout is gone.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn cached_build_script_uses_each_runtime_manifest_directory() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(
        std::env::temp_dir().join(format!("bay-build-paths-{}-{stamp}", std::process::id())),
    );
    std::fs::create_dir(&scratch.0).unwrap();
    let source = scratch.0.join("build.rs");
    std::fs::write(&source, include_str!("../build.rs")).unwrap();
    let executable = scratch
        .0
        .join(format!("build-script{}", std::env::consts::EXE_SUFFIX));
    let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compiled = Command::new(compiler)
        .env("CARGO_MANIFEST_DIR", scratch.0.join("original-checkout"))
        .arg("--edition=2024")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    for label in ["first", "second"] {
        let root = scratch.0.join(label);
        let manifest = root.join("packages/rust/bay-app");
        let components = root.join("apps/browser/src/components");
        let out = root.join("out");
        for path in [
            &manifest,
            &out,
            &components.join("site"),
            &components.join("developer"),
        ] {
            std::fs::create_dir_all(path).unwrap();
        }
        write(
            &components.join("site/selection.ts"),
            label,
            "const FOCUSED = `LABEL`;\nconst REPLACE = `${FOCUSED}:replace`;\nconst JUMP_TO_SELECTION = `${FOCUSED}:jump`;\n",
        );
        write(
            &components.join("developer/inspectorScript.ts"),
            label,
            "const SCRIPT = String.raw`LABEL:inspector`;\n",
        );
        write(
            &components.join("developer/jsonViewerScript.ts"),
            label,
            "const JSON_VIEWER_SCRIPT = String.raw`LABEL:json`;\n",
        );
        let sparkle = root.join("mock/Sparkle.framework");
        std::fs::create_dir_all(&sparkle).unwrap();
        std::fs::write(sparkle.join("Sparkle"), []).unwrap();
        let run = Command::new(&executable)
            .env("CARGO_MANIFEST_DIR", &manifest)
            .env("OUT_DIR", &out)
            .env("CARGO_CFG_TARGET_OS", "macos")
            .env("SPARKLE_FRAMEWORK", &sparkle)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        for (file, suffix) in [
            ("replace.js", "replace"),
            ("jump_to_selection.js", "jump"),
            ("inspector.js", "inspector"),
            ("json_viewer.js", "json"),
        ] {
            assert_eq!(
                std::fs::read_to_string(out.join(file)).unwrap(),
                format!("{label}:{suffix}")
            );
        }
        let directives = String::from_utf8(run.stdout).unwrap();
        let selection = manifest.join("../../../apps/browser/src/components/site/selection.ts");
        assert!(directives.contains(&format!("cargo:rerun-if-changed={}", selection.display())));
        assert!(directives.contains(&format!(
            "cargo:rustc-link-arg=-Wl,-rpath,{}",
            sparkle.parent().unwrap().display()
        )));
    }
}

fn write(path: &Path, label: &str, contents: &str) {
    std::fs::write(path, contents.replace("LABEL", label)).unwrap();
}
