use std::path::Path;
use std::process::Command;

fn bay(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_bay"))
        .args(args)
        .env("BAY_CDP_URL", "")
        .env("BAY_DATA_DIR", "/nonexistent")
        .output()
        .expect("the bay binary runs")
}

#[cfg(windows)]
#[test]
fn direct_plugin_entry_points_refuse_unsandboxed_startup() {
    // With empty stdin an unrestricted host would accept EOF and exit zero.
    for flag in ["--internal-plugin-host", "--internal-plugin-test-host"] {
        let output = bay(&[flag]);
        assert_eq!(output.status.code(), Some(1), "{flag}");
        assert!(output.stdout.is_empty(), "{flag}");
    }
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

#[test]
fn a_mod_checks_but_has_nothing_to_build_or_test() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let folder = root.join("docs/plugins/mods/active-stripe");
    let folder = folder.to_str().unwrap();
    let output = bay(&["plugins", "check", folder, "--json"]);
    assert_eq!(output.status.code(), Some(0));
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["kind"], "mod");
    assert_eq!(result["legacyRuntime"], false);
    for command in ["build", "test"] {
        let output = bay(&["plugins", command, folder]);
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("no script"));
    }
    let invalid = root.join("packages/plugin-sdk/mod-fixtures/invalid-mod");
    let output = bay(&["plugins", "check", invalid.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("sidebar.tab.radius"));
}

fn scratch(source: &str) -> std::process::Output {
    scratch_with(source, serde_json::json!([]))
}

fn scratch_with(source: &str, capabilities: serde_json::Value) -> std::process::Output {
    let folder = tempfile::tempdir().unwrap();
    let manifest = serde_json::json!({
        "manifestVersion":2,"apiVersion":1,"id":"scratch","name":"Test","version":"1","capabilities":capabilities
    });
    std::fs::write(folder.path().join("manifest.json"), manifest.to_string()).unwrap();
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
        "object undefined undefined undefined undefined"
    );
    assert!(report["heapBytes"].as_i64().unwrap() > 0);
    assert!(report["error"].is_null());
}

#[test]
fn scratch_runs_private_storage_and_picker_callbacks_in_disposable_profiles() {
    let grants = serde_json::json!([
        {"kind":"files","scope":{"type":"root","name":"private","access":"write"}},
        {"kind":"files","scope":{"type":"root","name":"private","access":"read"}},
        {"kind":"files","scope":{"type":"root","name":"project","access":"write"}},
        {"kind":"files","scope":{"type":"root","name":"project","access":"read"}},
        {"kind":"clipboard","scope":{"type":"clipboard","access":"read"}},
        {"kind":"clipboard","scope":{"type":"clipboard","access":"write"}}
    ]);
    let source = r#"
        const key = "count";
        if (await bay.storage.get({ key }) !== null || await bay.clipboard.read() !== null)
            throw new Error("Previous run survived");
        await bay.storage.set({ key, value: 42 });
        await bay.clipboard.write({text: "demo"});
        console.log(await bay.storage.get({ key }), await bay.clipboard.read());
        const path = "test.txt", data = "AAEC/w==";
        await bay.files.write({root:"private",path,data});
        console.log(await bay.files.read({root:"private",path}));
        bay.files.onPicked(async ({name:root,granted}) => {
            if (!granted) throw new Error("Missing grant");
            const denied = await bay.clipboard.read().then(() => false, () => true);
            if (!denied) throw new Error("Borrowed user gesture");
            await bay.files.write({root,path,data});
            console.log(root,await bay.files.read({root,path}));
        });
        await bay.files.pick({name:"project"});
        const denied = await bay.files.write({root:"project",path,data}).then(() => false, () => true);
        if (!denied) throw new Error("Premature grant");
    "#;
    for _ in 0..2 {
        let run = scratch_with(source, grants.clone());
        assert!(run.status.success(), "{run:?}");
        let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(
            report["logs"],
            serde_json::json!(["42 demo", "AAEC/w==", "project AAEC/w=="])
        );
    }
}

#[test]
fn scratch_keeps_secrets_in_memory_and_denies_ambient_authority() {
    let grants = serde_json::json!([
        {"kind":"secrets","scope":{"type":"named","name":"key"}},
        {"kind":"network","scope":{"type":"origin","origin":"https://example.org"}},
        {"kind":"processes","scope":{"type":"executable","path":"/bin/echo","trusted":true}}
    ]);
    let run = scratch_with(
        r#"
        const name = "key", value = "mock-password";
        if (await bay.secrets.get({name}) !== null) throw new Error("Nonempty secret");
        await bay.secrets.set({name,value});
        if (await bay.secrets.get({name}) !== value) throw new Error("Missing secret");
        console.log(await bay.secrets.get({name}));
        await bay.secrets.delete({name});
        if (await bay.secrets.get({name}) !== null) throw new Error("Secret survived");
        for (const call of [
            () => bay.secrets.get({name:"other"}),
            () => bay.files.pick({name:"other"}),
            () => bay.files.write({root:"private",path:"test",data:"AA=="}),
            () => bay.clipboard.read(),
            () => bay.clipboard.write({text:"test"}),
            () => bay.browser.snapshot(),
            () => bay.network.fetch({url:"https://example.org"}),
            () => bay.process.spawn({path:"/bin/echo"})
        ]) {
            try { await call(); } catch { continue; }
            throw new Error("Unexpected permission");
        }
    "#,
        grants,
    );
    assert!(run.status.success(), "{run:?}");
    assert!(!String::from_utf8_lossy(&run.stdout).contains("mock-password"));
}

#[test]
fn scratch_interrupts_loops_and_recovers_after_failure() {
    let run = scratch("for (;;) {}");
    assert!(!run.status.success());
    assert!(
        String::from_utf8_lossy(&run.stdout).contains("deadline exceeded"),
        "{run:?}"
    );
    let recovered = scratch("console.log('recovered')");
    assert!(recovered.status.success(), "{recovered:?}");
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

#[test]
fn plugin_build_defaults_to_native_tsx_and_includes_only_declared_page_assets() {
    let dir = plugin_project();
    let root = dir.path();
    let build = || bay(&["plugins", "build", root.to_str().unwrap()]);
    let declare = |script: &str| {
        let manifest = serde_json::json!({
            "manifestVersion":2, "apiVersion":1, "id":"demo", "name":"Demo", "version":"1",
            "capabilities":[
                {"kind":"page.script", "scope":{"type":"named","name":script}},
                {"kind":"page.style", "scope":{"type":"named","name":"page/style.css"}},
                {"kind":"page.extension", "scope":{"type":"named","name":"page/manifest.json"}}
            ]
        });
        std::fs::write(root.join("manifest.json"), manifest.to_string()).unwrap();
    };
    let page = root.join("page");
    std::fs::create_dir(&page).unwrap();
    std::fs::write(page.join("manifest.json"), "{}").unwrap();
    std::fs::write(page.join("script.js"), "hello").unwrap();
    std::fs::write(page.join("style.css"), "body {}").unwrap();
    std::fs::write(page.join("unused.js"), "private").unwrap();
    std::fs::write(
        root.join("main.tsx"),
        "console.log(JSON.stringify(<><text>Hello</text></>));",
    )
    .unwrap();
    declare("page/script.js");
    let output = build();
    assert!(output.status.success(), "{output:?}");
    let dist = root.join("dist");
    let code = std::fs::read_to_string(dist.join("main.js")).unwrap();
    assert!(code.contains("bay.ui.element"));
    assert!(code.contains("bay.ui.Fragment"));
    assert!(!dist.join("page/unused.js").exists());
    for file in ["script.js", "style.css", "manifest.json"] {
        assert_eq!(
            std::fs::read(dist.join("page").join(file)).unwrap(),
            std::fs::read(page.join(file)).unwrap()
        );
    }
    assert!(build().status.success());
    for file in [
        "../escape.js",
        "dist/main.js",
        "manifest.json",
        "page/missing.js",
    ] {
        declare(file);
        assert!(!build().status.success(), "{file}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&page, root.join("linked")).unwrap();
        declare("linked/script.js");
        assert!(!build().status.success());
    }
    declare("page/script.js");
    std::fs::write(dist.join("page/script.js"), "edited").unwrap();
    assert!(!build().status.success());
}

#[test]
fn plugin_init_builds_a_self_contained_project_and_tests_an_isolated_command() {
    use serde_json::{Value, json};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("demo");
    let dir = root.to_str().unwrap();
    let created = bay(&["plugins", "init", dir]);
    assert!(created.status.success(), "{created:?}");
    for path in [
        "sdk/index.d.ts",
        "sdk/runtime.d.ts",
        "sdk/manifest.schema.json",
        "sdk/host-methods.json",
        "README.md",
        "tsconfig.json",
        "dist/main.js",
        "dist/main.js.map",
    ] {
        assert!(root.join(path).is_file(), "{path}");
    }
    assert!(!root.join("dist/sdk").exists());
    let dist = root.join("dist");
    let folder = dist.to_str().unwrap();
    assert!(bay(&["plugins", "check", folder]).status.success());
    let test = |name, input| {
        bay(&[
            "plugins",
            "test",
            folder,
            "--command",
            name,
            "--input",
            input,
        ])
    };
    for _ in 0..2 {
        let output = test("hello", r#""Ada""#);
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["result"], json!({"message":"Hello, Ada!","count":1}));
    }
    assert!(!test("hello", "invalid").status.success());
    assert!(!test("other", "null").status.success());
    let source = "import { run } from './action';\nbay.commands.on('hello',run);";
    std::fs::write(root.join("main.ts"), source).unwrap();
    std::fs::write(
        root.join("action.ts"),
        "export function run(): never {\n  throw new Error('test failure');\n}",
    )
    .unwrap();
    assert!(!bay(&["plugins", "init", dir]).status.success());
    assert_eq!(
        std::fs::read_to_string(root.join("main.ts")).unwrap(),
        source
    );
    assert!(bay(&["plugins", "build", dir]).status.success());
    let output = test("hello", "null");
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        report["error"].as_str().unwrap().contains("action.ts:2:"),
        "{report}"
    );
    std::fs::write(dist.join("main.js.map"), "bad map").unwrap();
    let output = test("hello", "null");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        report["error"].as_str().unwrap().contains("main.js:"),
        "{report}"
    );
}

#[test]
fn plugin_host_rejects_invalid_input_before_looking_for_the_desktop() {
    for args in [
        &["run", "bad"][..],
        &["run", "demo:cmd;foo"],
        &["run", "demo:hello", "--input", "!"],
        &[
            "update",
            "--catalog",
            "demo",
            "--url",
            "http://example.org/update",
        ],
        &["remove", "/tmp/demo"],
    ] {
        let output = bay(&[&["plugins"][..], args].concat());
        assert_eq!(output.status.code(), Some(1), "{args:?} {output:?}");
    }
    assert_eq!(bay(&["plugins", "list"]).status.code(), Some(2));
}

#[cfg(unix)]
#[tokio::test]
async fn plugin_host_uses_one_authenticated_connection_and_preserves_json_input() {
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use std::os::unix::fs::PermissionsExt;
    use tokio_tungstenite::{accept_async, tungstenite::Message};
    let root = tempfile::tempdir().unwrap();
    let control = bay_cli::endpoint::chromium_root(root.path()).join("BayControl.json");
    std::fs::create_dir_all(control.parent().unwrap()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let manifest = json!({"port":listener.local_addr().unwrap().port(),"browser":"/devtools/browser/test","token":"0000000000000000","pid":std::process::id()});
    std::fs::write(&control, manifest.to_string()).unwrap();
    std::fs::set_permissions(control, std::fs::Permissions::from_mode(0o600)).unwrap();
    let input = json!({"text":"$(echo hi); ' \" \n","nested":[1,true]});
    let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_bay"));
    process
        .args([
            "plugins",
            "run",
            "demo:hello",
            "--input",
            &input.to_string(),
        ])
        .env("BAY_DATA_DIR", root.path())
        .env("BAY_CDP_URL", "ws://127.0.0.1:1/devtools/browser/wrong");
    let server = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        // It says who runs it first, and doesn't wait for the answer.
        let caller: Value =
            serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(caller["method"], "Bay.caller");
        assert!(caller["params"]["name"].is_string());
        for (params, result) in [
            (
                json!({"op":"run","args":{"id":"demo","command":"hello","input":input}}),
                json!({"pending":"first"}),
            ),
            (json!({"poll":"first"}), json!({"pending":"first"})),
            (json!({"poll":"first"}), json!({"value":input})),
        ] {
            let request: Value =
                serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap())
                    .unwrap();
            assert_eq!(request["method"], "Bay.plugins");
            assert_eq!(request["params"], params);
            let reply = json!({"id":request["id"],"result":result});
            socket
                .send(Message::Text(reply.to_string().into()))
                .await
                .unwrap();
        }
        let _ = socket.next().await;
    };
    let (output, ()) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(process.output(), server)
    })
    .await
    .unwrap();
    let output = output.unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        input
    );
}

#[test]
fn scratch_commands_require_export_and_hide_private_results() {
    use serde_json::{Value, json};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let run = |manifest: &Value| {
        std::fs::write(root.join("manifest.json"), manifest.to_string()).unwrap();
        bay(&[
            "plugins",
            "test",
            root.to_str().unwrap(),
            "--command",
            "hello",
        ])
    };
    let mut manifest = json!({
        "manifestVersion":2,"apiVersion":1,"id":"demo","name":"Demo","version":"1",
        "contributes":{"commands":[{"id":"hello","title":"Hello"}]},
        "capabilities":[{"kind":"clipboard","scope":{"type":"clipboard","access":"read"}}]
    });
    std::fs::write(
        root.join("main.js"),
        "bay.commands.on('hello', () => bay.clipboard.read());",
    )
    .unwrap();
    assert!(!run(&manifest).status.success());
    manifest["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"cli.command","scope":{"type":"named","name":"hello"}}));
    manifest["contributes"]["commands"][0]["needs"] = json!("page");
    assert!(!run(&manifest).status.success());
    manifest["contributes"]["commands"][0]
        .as_object_mut()
        .unwrap()
        .remove("needs");
    let output = run(&manifest);
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("unavailable in scratch mode")
    );
    manifest["capabilities"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"secrets","scope":{"type":"named","name":"key"}}));
    for (code, success) in [
        ("return 'private-command-data';", true),
        ("throw Error('private-command-data');", false),
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "bay.commands.on('hello', () => {{console.log('private-command-data'); {code} }});"
            ),
        )
        .unwrap();
        let output = run(&manifest);
        assert_eq!(output.status.success(), success, "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!report.to_string().contains("private-command-data"));
        assert!(report.get("location").is_none());
        assert!(report.get("result").is_none());
    }
}

#[test]
fn cli_local_copy_uses_the_desktop_consent_and_never_arguments() {
    let root = tempfile::tempdir().unwrap();
    let docs = bay_cli::browsing::documents_root(root.path());
    let session = "28fafbc7-fd9b-468e-b18c-253af97b3020";
    let install = "74e72acf-abf2-46ac-9ad0-ccdb05607b5a";
    std::fs::create_dir_all(&docs).unwrap();
    for sharing in [false, true] {
        let state=serde_json::json!({"version":2,"epoch":1,"sessionOpen":true,"sessionId":session,"installId":install,"sharing":sharing}).to_string();
        std::fs::write(docs.join("telemetry.json"), &state).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_bay"))
            .args(["plugins", "check", "/nonexistent/private-argument"])
            .env("BAY_DATA_DIR", root.path())
            .env_remove("BAY_TEST_TELEMETRY_ENDPOINT")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            std::fs::read_to_string(docs.join("telemetry.json")).unwrap(),
            state
        );
        let invalid = Command::new(env!("CARGO_BIN_EXE_bay"))
            .args(["computer", "call", "click", "-p", "label=private-argument"])
            .env("BAY_DATA_DIR", root.path())
            .env_remove("BAY_TEST_TELEMETRY_ENDPOINT")
            .output()
            .unwrap();
        assert_eq!(invalid.status.code(), Some(1));
        let folder = docs.join("Telemetry/local");
        let logs = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| {
                let file = entry.unwrap();
                assert!(file.file_name().to_string_lossy().starts_with("cli-"));
                std::fs::read_to_string(file.path()).unwrap()
            })
            .collect::<String>();
        assert!(!logs.contains("private-argument"));
        let action = logs
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|event| event["event"] == "computer_action" && event["sent"] == sharing)
            .unwrap();
        assert_eq!(action["properties"]["tool"], "click");
        assert_eq!(action["properties"]["success"], false);
        let record: serde_json::Value = logs
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|event| {
                event["event"] == "cli_command"
                    && event["properties"]["command"] == "plugins"
                    && event["sent"] == sharing
            })
            .unwrap();
        assert_eq!(record["event"], "cli_command");
        assert_eq!(record["properties"]["command"], "plugins");
        assert_eq!(record["properties"]["success"], false);
        assert_eq!(record["$session_id"].as_str(), sharing.then_some(session));
        assert_eq!(record["distinct_id"].as_str(), sharing.then_some(install));
    }
}

#[test]
fn a_repl_error_says_what_went_wrong() {
    use std::io::Write;

    let mut repl = Command::new(env!("CARGO_BIN_EXE_bay"))
        .arg("repl")
        .env("BAY_DATA_DIR", "/nonexistent")
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    repl.stdin
        .take()
        .unwrap()
        .write_all(b"(() => { throw new RangeError('too far') })()\n")
        .unwrap();
    let output = repl.wait_with_output().unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("RangeError: too far"), "{stderr}");
}

#[test]
fn bare_command_prints_help_and_computer_setup_needs_no_bundle() {
    let help = bay(&[]);
    assert!(help.status.success());
    assert_eq!(help.stdout, bay(&["--help"]).stdout);
    let setup = bay(&["computer", "setup"]);
    assert!(setup.status.success());
    assert!(String::from_utf8_lossy(&setup.stdout).contains("nothing to install"));
    let display = bay(&["computer", "display", "run", "nonexistent"]);
    assert!(!display.status.success());
    assert!(String::from_utf8_lossy(&display.stderr).contains("unsupported"));
}

#[test]
fn computer_stdin_reaches_validation_without_posting_input() {
    use std::{io::Write, process::Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_bay"))
        .env("BAY_DATA_DIR", "/nonexistent")
        .args(["computer", "call", "click", "--params", "-"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"x":1}"#)
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    let message = String::from_utf8_lossy(&result.stderr);
    assert!(
        message.contains("numeric") || message.contains("unsupported"),
        "{message}"
    );
}

#[test]
fn hooks_reject_zero_and_keep_the_installing_shells_data_root() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bay"))
            .current_dir(dir.path())
            .env("BAY_DATA_DIR", "profile")
            .args(args)
            .output()
            .unwrap()
    };
    let bad = run(&["hooks", "add", "timer", "--every", "0", "--call", "ping"]);
    assert_eq!(bad.status.code(), Some(2));
    let service = run(&["hooks", "--json", "install", "--dry-run"]);
    let result: serde_json::Value = serde_json::from_slice(&service.stdout).unwrap();
    let content = result["content"].as_str().unwrap();
    assert!(content.contains("--data-dir"));
    // The folder's own name, since systems spell the way to it differently.
    let profile = Path::new(dir.path().file_name().unwrap()).join("profile");
    assert!(content.contains(profile.to_str().unwrap()), "{content}");
}

#[test]
fn cli_telemetry_spools_commands_without_opening_a_connection() {
    let root = tempfile::tempdir().unwrap();
    let docs = bay_cli::browsing::documents_root(root.path());
    std::fs::create_dir_all(&docs).unwrap();
    let state = serde_json::json!({"version":2,"sharing":true,"epoch":1,
        "installId":"74e72acf-abf2-46ac-9ad0-ccdb05607b5a"})
    .to_string();
    std::fs::write(docs.join(bay_telemetry::STATE_DOC), &state).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/otel/v1/logs", listener.local_addr().unwrap());
    for _ in 0..3 {
        let output = Command::new(env!("CARGO_BIN_EXE_bay"))
            .args(["plugins", "check", "/nonexistent/private-argument"])
            .env("BAY_DATA_DIR", root.path())
            .env("BAY_TEST_TELEMETRY_ENDPOINT", &url)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let lines = std::fs::read_to_string(docs.join(bay_telemetry::cli::filename(true))).unwrap();
    assert_eq!(lines.lines().count(), 3);
    assert!(!lines.contains("private-argument"));
    assert!(!docs.join(bay_telemetry::QUEUE_DOC).exists());
    assert_eq!(
        std::fs::read_to_string(docs.join(bay_telemetry::STATE_DOC)).unwrap(),
        state
    );
}
