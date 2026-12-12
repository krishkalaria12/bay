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
