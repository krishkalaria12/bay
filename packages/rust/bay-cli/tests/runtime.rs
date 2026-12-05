use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bay_cli::endpoint::Endpoint;
use bay_cli::engine::{self, ExecFailure, ExecOptions};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn browser() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!(
        "ws://{}/devtools/browser/runtime",
        listener.local_addr().unwrap()
    );
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut websocket = tokio_tungstenite::accept_async(stream).await.unwrap();
        while let Some(Ok(message)) = websocket.next().await {
            if let Ok(text) = message.to_text()
                && let Ok(request) = serde_json::from_str::<Value>(text)
            {
                websocket
                    .send(tokio_tungstenite::tungstenite::Message::Text(
                        json!({"id": request["id"], "result": {"targetInfos": []}})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .unwrap();
            }
        }
    });
    (endpoint, server)
}

async fn evaluate(source: &str) -> Result<Value, ExecFailure> {
    let (ws, server) = browser().await;
    let result = engine::run(
        source,
        ExecOptions {
            endpoint: Endpoint {
                ws,
                source: "runtime test".into(),
                explicit: true,
                active: None,
            },
            filename: "runtime-test.ts".into(),
            root: None,
            timeout_seconds: Some(3.0),
        },
    )
    .await;
    server.abort();
    result.map(|result| serde_json::from_str(&result.json.unwrap()).unwrap())
}

#[tokio::test]
async fn runtime_url_query_encoding_and_timers_work_in_real_snippets() {
    let value = evaluate(r#"
        const url = new URL('../hello?q=old', 'https://EXAMPLE.com/a/b');
        const params = url.searchParams;
        params.set('q', 'a b'); params.append('q', '🌊');
        url.hash = 'part';
        url.hostname = 'other.example';
        const encoded = new TextEncoder().encode('A🌊');
        const destination = new Uint8Array(4);
        const into = new TextEncoder().encodeInto('🌊!', destination);
        let cancelled = true;
        const id = setTimeout(() => { cancelled = false; }, 1);
        clearTimeout(id);
        const tick = await new Promise(resolve => setTimeout(resolve, 5, 'done'));
        let steps = 0;
        await new Promise(resolve => {
          const id = setInterval(() => {
            steps++; if (steps === 2) { clearInterval(id); resolve(); }
          }, 1);
        });
        [url.href, params.getAll('q'), new TextDecoder().decode(encoded), into,
         [...destination], cancelled, tick, URL.canParse('invalid'), URL.parse('invalid'),
         process.platform, typeof process.env, process.cwd().length > 0, Array.isArray(process.argv), steps]
    "#).await.unwrap();
    assert_eq!(
        value[0],
        "https://other.example/hello?q=a+b&q=%F0%9F%8C%8A#part"
    );
    assert_eq!(value[1], json!(["a b", "🌊"]));
    assert_eq!(value[2], "A🌊");
    assert_eq!(value[3], json!({"read": 2, "written": 4}));
    assert_eq!(value[4], json!([240, 159, 140, 138]));
    assert_eq!(value[5], true);
    assert_eq!(value[6], "done");
    assert_eq!(value[7], false);
    assert!(value[8].is_null());
    assert_eq!(value[10], "object");
    assert_eq!(value[11], true);
    assert_eq!(value[12], true);
    assert_eq!(value[13], 2);
}

#[tokio::test]
async fn runtime_fetch_posts_bytes_and_exposes_response_headers_and_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let http = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let header_end = loop {
            let mut bytes = [0u8; 1024];
            let n = stream.read(&mut bytes).await.unwrap();
            assert!(n > 0);
            request.extend_from_slice(&bytes[..n]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
        assert!(headers.starts_with("post /query http/1.1"));
        assert!(headers.contains("x-runtime: yes"));
        let length: usize = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        while request.len() < header_end + length {
            let mut bytes = [0u8; 1024];
            let n = stream.read(&mut bytes).await.unwrap();
            assert!(n > 0);
            request.extend_from_slice(&bytes[..n]);
        }
        assert_eq!(&request[header_end..header_end + length], b"q=a+b");
        let body = br#"{"answer":42}"#;
        let headers = format!(
            "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nX-Result: yes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(headers.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
    });
    let value = evaluate(&format!(r#"
        const response = await fetch('http://{address}/query', {{
            method: 'POST', headers: {{'X-Runtime': 'yes'}}, body: new URLSearchParams({{q: 'a b'}})
        }});
        const copy = response.clone();
        const body = await response.json();
        let consumed = false; try {{ await response.text(); }} catch {{ consumed = true; }}
        [response.status, response.ok, response.headers.get('x-result'), body, consumed, await copy.text()]
    "#)).await.unwrap();
    http.await.unwrap();
    assert_eq!(
        value,
        json!([201, true, "yes", {"answer": 42}, true, "{\"answer\":42}"])
    );
}

#[tokio::test]
async fn runtime_files_round_trip_and_invalid_inputs_fail_explicitly() {
    let dir = tempfile::tempdir().unwrap();
    let path = serde_json::to_string(&dir.path().join("snippet.txt").to_string_lossy()).unwrap();
    let value = evaluate(&format!(r#"
        const file = Bun.file({path});
        const before = await file.exists();
        const written = await Bun.write(file, 'hello 🌊');
        await Bun.sleep(1);
        const errors = [];
        for (const action of [
            () => new URL('invalid'),
            () => new TextDecoder('latin1'),
            () => new TextDecoder('utf8', {{fatal: true}}).decode(new Uint8Array([255])),
            () => new Headers({{'bad name': 'value'}}),
            () => setTimeout('code', 1),
            () => new URLSearchParams([['one']])
        ]) {{ try {{ action(); errors.push(false); }} catch {{ errors.push(true); }} }}
        try {{ await fetch('file:///tmp/private'); errors.push(false); }} catch {{ errors.push(true); }}
        [before, written, file.size, await file.exists(), await file.text(), errors]
    "#)).await.unwrap();
    assert_eq!(
        value,
        json!([
            false,
            10,
            10,
            true,
            "hello 🌊",
            [true, true, true, true, true, true, true]
        ])
    );
}

#[tokio::test]
async fn runtime_timeout_interrupts_a_tight_loop_with_a_process_watchdog() {
    let (ws, server) = browser().await;
    let mut process = Command::new(env!("CARGO_BIN_EXE_bay"))
        .args(["exec", "while (true) {}", "--ws", &ws, "--timeout", "0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if let Some(status) = process.try_wait().unwrap() {
            assert_eq!(status.code(), Some(1));
            let output = process.wait_with_output().unwrap();
            assert!(String::from_utf8_lossy(&output.stderr).contains("timed out"));
            break;
        }
        if started.elapsed() > Duration::from_secs(5) {
            process.kill().unwrap();
            let _ = process.wait();
            panic!("the snippet ignored its deadline");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    server.abort();
}

#[cfg(unix)]
async fn assert_runtime_interruption(signal: i32) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let (ws, server) = browser().await;
    let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_bay"))
        .args(["exec", "console.log('ready'); while (true) {}", "--ws", &ws])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stdout = process.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let ready = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.as_deref(), Some("ready"));
    // The child has registered its signal listener and is now occupying QuickJS's executor thread.
    assert_eq!(
        unsafe { libc::kill(process.id().unwrap() as i32, signal) },
        0
    );
    let status = tokio::time::timeout(Duration::from_secs(5), process.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.code(), Some(130));
    server.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn runtime_ctrl_c_interrupts_a_tight_loop_and_exits_130() {
    assert_runtime_interruption(libc::SIGINT).await;
}

#[cfg(unix)]
#[tokio::test]
async fn runtime_sigterm_interrupts_a_tight_loop_and_exits_130() {
    assert_runtime_interruption(libc::SIGTERM).await;
}
