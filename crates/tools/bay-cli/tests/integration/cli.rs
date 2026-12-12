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
