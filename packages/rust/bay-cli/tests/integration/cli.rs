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
fn prints_version() {
    let output = bay(&["--version"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), format!("bay {}", bay_cli::version::VERSION));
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
fn rejects_invalid_arguments() {
    let cases: &[&[&str]] = &[
        &["exec", "--port"],
        &["exec", "1", "--port", "123abc"],
        &["exec", "1", "--timeout", "NaN"],
        &["exec", "1", "--timeout", "-1"],
        &["exec", "1", "--timeout", "Infinity"],
        &["exec", "1", "--unknown"],
        &["exec", "1", "2"],
        &["scripts", "new", "--match"],
        &["scripts", "test", "file.ts", "--wait", "NaN"],
        &["scripts", "install", "file.ts", "--data-dir"],
        &["scripts", "list", "--data-dir"],
        &["skills", "install", "--target"],
        &["skills", "install", "--target", "constructor"],
        &["skills", "typo"],
        &["on", "tab-opened"],
        &["on", "page-done", "--", "true"],
        &["on", "tab-opened", "--parallel", "0", "--", "true"],
        &["mcp", "serve", "--agent", "BadAgent"],
        &["mcp", "install", "--agent", "unknown"],
    ];

    for args in cases {
        let output = bay(args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "expected exit 1 for {args:?}, got {:?} (stderr: {stderr})",
            output.status.code()
        );
        assert!(
            stderr.starts_with("bay exec:")
                || stderr.starts_with("bay scripts:")
                || stderr.starts_with("bay skills:")
                || stderr.starts_with("bay on:")
                || stderr.starts_with("bay mcp:"),
            "unexpected stderr for {args:?}: {stderr}"
        );
    }
}
