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
