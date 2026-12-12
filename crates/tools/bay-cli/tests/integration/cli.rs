use std::process::Command;

fn bay(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_bay"))
        .args(args)
        .env("BAY_CDP_URL", "")
        .env("BAY_DATA_DIR", "/nonexistent")
        .output()
        .expect("the bay binary runs")
}

#[test]
fn redacts_control_tokens_from_parser_errors() {
    let cases: &[&[&str]] = &[
        &[
            "exec",
            "1",
            "ws://127.0.0.1:9222/devtools/browser/test?token=argument-secret-12345",
        ],
        &[
            "exec",
            "1",
            "--port",
            "ws://127.0.0.1:9222/devtools/browser/test?token=argument-secret-12345",
        ],
    ];

    for args in cases {
        let output = bay(args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr.contains("token=***"), "stderr was: {stderr}");
        assert!(
            !stderr.contains("argument-secret-12345"),
            "stderr leaked secret: {stderr}"
        );
    }
}

#[test]
fn plugin_check_is_offline_reports_versions_and_never_executes_scripts() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for (fixture, version, runtime) in [("hello-bay", 1, true), ("v2-declarations", 2, false)] {
        let folder = root.join("docs/plugins").join(fixture);
        let output = bay(&["plugins", "check", folder.to_str().unwrap(), "--json"]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["valid"], true);
        assert_eq!(result["manifestVersion"], version);
        assert_eq!(result["legacyRuntime"], runtime);
        assert_eq!(result["sha256"].as_str().unwrap().len(), 64);
    }
    let output = bay(&["plugins", "check", "/nonexistent/plugin", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["valid"], false);
    assert!(result["error"].as_str().unwrap().contains("directory"));
}

fn scratch(source: &str) -> std::process::Output {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("manifest.json"),
        r#"{"manifestVersion":2,"apiVersion":1,"id":"scratch","name":"Test","version":"1","capabilities":[]}"#).unwrap();
    std::fs::write(folder.path().join("main.js"), source).unwrap();
    bay(&["plugins", "test", folder.path().to_str().unwrap()])
}

#[test]
fn scratch_runs_modules_without_browser_or_native_authority() {
    let run = scratch(
        "await Promise.resolve(); console.log(typeof bay, typeof fetch, typeof process, typeof require, typeof browser);",
    );
    assert!(run.status.success(), "{run:?}");
    let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(
        report["logs"][0],
        "undefined undefined undefined undefined undefined"
    );
    assert!(report["heapBytes"].as_i64().unwrap() > 0);
    assert!(report["error"].is_null());
}

#[test]
fn scratch_interrupts_loops_and_recovers_after_failure() {
    let run = scratch("for (;;) {}");
    assert!(!run.status.success());
    assert!(
        String::from_utf8_lossy(&run.stdout).contains("deadline exceeded"),
        "{run:?}"
    );
    assert!(scratch("console.log('recovered')").status.success());
}

#[test]
fn scratch_rejects_failed_or_unfinished_jobs_and_memory_exhaustion() {
    for source in [
        "throw new Error('failed')",
        "await new Promise(() => {})",
        "Promise.reject('lost')",
        "new ArrayBuffer(64 * 1024 * 1024)",
        "import './missing.js'",
    ] {
        let run = scratch(source);
        assert!(!run.status.success(), "{source}: {run:?}");
        let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
        assert!(report["error"].is_string(), "{source}: {report}");
    }
    assert!(
        scratch("Promise.reject('handled').catch(() => {})")
            .status
            .success()
    );
}

#[test]
fn scratch_bounds_entry_and_log_data() {
    let run = scratch("for (let i=0; i<500; ++i) console.log(i)");
    assert!(run.status.success(), "{run:?}");
    let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["logs"].as_array().unwrap().len(), 32);
    assert_eq!(report["truncated"], true);
    let run = scratch(&" ".repeat(1024 * 1024 + 1));
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("exceeds"));
}

fn plugin_project() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("manifest.json"),
        r#"{"manifestVersion":2,"apiVersion":1,"id":"demo","name":"Demo","version":"1","main":"built/main.js"}"#).unwrap();
    folder
}

#[test]
fn plugin_build_emits_portable_tsx_and_maps_and_preserves_modified_output() {
    let dir = plugin_project();
    let root = dir.path();
    let build = || bay(&["plugins", "build", root.to_str().unwrap()]);
    std::fs::write(root.join("math.ts"), "export const answer: number = 42;").unwrap();
    std::fs::write(
        root.join("main.tsx"),
        r#"/** @jsx render */
/** @jsxRuntime classic */
import { answer } from './math';
const render = (name: string, props: {n:number}) => name + ':' + props.n;
console.log(<result n={answer} />);"#,
    )
    .unwrap();
    std::fs::write(root.join("unused.txt"), "private").unwrap();
    let first = build();
    assert!(first.status.success(), "{first:?}");
    let dist = root.join("dist");
    let script = dist.join("built/main.js");
    let code = std::fs::read_to_string(&script).unwrap();
    let encoded = std::fs::read_to_string(dist.join("built/main.js.map")).unwrap();
    let map: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(map["sources"], serde_json::json!(["math.ts", "main.tsx"]));
    assert!(map["mappings"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(code.contains("//# sourceMappingURL="));
    assert!(!code.contains(root.canonicalize().unwrap().to_str().unwrap()));
    assert!(!encoded.contains(root.canonicalize().unwrap().to_str().unwrap()));
    assert!(!dist.join("unused.txt").exists());
    let output = bay(&["plugins", "test", dist.to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("result:42"));
    assert!(build().status.success());
    assert_eq!(std::fs::read_to_string(&script).unwrap(), code);
    std::fs::write(&script, "manual edits").unwrap();
    assert!(!build().status.success());
    assert_eq!(std::fs::read_to_string(&script).unwrap(), "manual edits");
}

#[test]
fn plugin_build_rejects_escaping_entries_imports_and_unowned_output() {
    let parent = tempfile::tempdir().unwrap();
    let dir = plugin_project();
    let root = dir.path();
    let outside = parent.path().join("elsewhere.ts");
    std::fs::write(&outside, "throw new Error('outside')").unwrap();
    let build = || bay(&["plugins", "build", root.to_str().unwrap()]);
    let entry = root.join("main.ts");
    std::fs::write(
        &entry,
        format!("import '{}';", outside.to_string_lossy().replace('\\', "/")),
    )
    .unwrap();
    assert!(!build().status.success());
    assert!(
        !bay(&[
            "plugins",
            "build",
            root.to_str().unwrap(),
            "--entry",
            outside.to_str().unwrap()
        ])
        .status
        .success()
    );
    assert!(!root.join("dist").exists());
    std::fs::write(entry, "const a: number = 1;").unwrap();
    std::fs::create_dir(root.join("dist")).unwrap();
    let user_file = root.join("dist/author.txt");
    std::fs::write(&user_file, "keep").unwrap();
    assert!(!build().status.success());
    assert_eq!(std::fs::read_to_string(user_file).unwrap(), "keep");
}
