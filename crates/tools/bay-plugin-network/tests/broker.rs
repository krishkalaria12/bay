//! Exercise the helper and its parent's real pipes, using loopback only.
use bay_plugins::{
    manifest::{self, Manifest},
    network::{Command as BrokerCommand, MAX_SOCKETS, Open},
};
use bay_runtime::plugin_net::Network;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn broker(kind: &str, name: &str) -> (Network, Manifest) {
    let scope = if kind == "network" {
        json!({"type":"origin","origin":name})
    } else {
        json!({"type":"named","name":name})
    };
    let m=manifest::check(&json!({"id":"fixture","name":"Fixture","version":"1.0.0","manifestVersion":2,"apiVersion":1,
    "capabilities":[{"kind":kind,"scope":scope}]}).to_string()).unwrap();
    (
        Network::with_helper(env!("CARGO_BIN_EXE_bay-plugin-network").into()),
        m,
    )
}

fn read(net: &Network, m: &Manifest, h: &Value) -> Result<Value, String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let event = net.call(m, "network.read", h.clone())?;
        if event["pending"] != true {
            return Ok(event);
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("no broker response");
}

fn http(reply: &'static [u8]) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        let (mut conn, _) = server.accept().unwrap();
        let mut buf = [0; 4096];
        assert!(conn.read(&mut buf).unwrap() > 0);
        conn.write_all(reply).unwrap();
    });
    url
}

#[test]
fn binary_response_and_automatic_retirement() {
    let url = http(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n\0\xffA");
    let (net, m) = broker("network", &url);
    assert!(
        net.call(
            &m,
            "network.fetch",
            json!({"url":url,"headers":{"Host":"other"}})
        )
        .is_err()
    );
    assert!(
        net.call(&m, "network.tcp", json!({"address":&url[7..]}))
            .is_err()
    );
    let h = net.call(&m, "network.fetch", json!({"url":url})).unwrap();
    assert_eq!(read(&net, &m, &h).unwrap()["status"], 200);
    assert_eq!(read(&net, &m, &h).unwrap()["data"], "AP9B");
    assert_eq!(read(&net, &m, &h).unwrap()["done"], true);
    assert_eq!(net.count(), 0);
}

#[test]
fn redirects_and_oversized_streams_fail_closed() {
    for (reply,error) in [
        (&b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/secret\r\nContent-Length: 0\r\n\r\n"[..],"Redirect denied"),
        (&b"HTTP/1.1 200 OK\r\nContent-Length: 16777217\r\n\r\n"[..],"Response too large"),
    ] {
        let url=http(reply);
        let (net,m)=broker("network",&url);
        let h=net.call(&m,"network.fetch",json!({"url":url})).unwrap();
        assert_eq!(read(&net,&m,&h).unwrap_err(),error);
        assert_eq!(net.count(),0);
    }
}

#[test]
fn tcp_stream_is_revoked_on_cancel_and_stop() {
    for cancel in [true, false] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap().to_string();
        let (net, m) = broker("tcp", &addr);
        assert!(
            net.call(&m, "network.tcp", json!({"address":"localhost:1"}))
                .is_err()
        );
        let h = net
            .call(&m, "network.tcp", json!({"address":addr}))
            .unwrap();
        let t = thread::spawn(move || {
            let (mut conn, _) = server.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut buf = [0; 2];
            conn.read_exact(&mut buf).unwrap();
            conn.write_all(&buf).unwrap();
            // The helper is killed: Unix closes its socket (end of stream), Windows resets it.
            match conn.read(&mut buf) {
                Ok(n) => assert_eq!(n, 0),
                Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset),
            }
        });
        net.call(
            &m,
            "network.write",
            json!({"handle":h["handle"],"data":"aGk="}),
        )
        .unwrap();
        assert_eq!(read(&net, &m, &h).unwrap()["data"], "aGk=");
        if cancel {
            net.call(&m, "network.cancel", h.clone()).unwrap();
        } else {
            net.stop();
        }
        assert!(net.call(&m, "network.read", h).is_err());
        t.join().unwrap();
    }
}

#[tokio::test]
async fn websocket_roundtrip() {
    use futures_util::{SinkExt, StreamExt};
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("ws://{}", server.local_addr().unwrap());
    let (net, m) = broker("webSocket", &origin);
    let task = tokio::spawn(async move {
        let (client, _) = server.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(client).await.unwrap();
        let msg = ws.next().await.unwrap().unwrap();
        ws.send(msg).await.unwrap();
        ws.close(None).await.unwrap();
    });
    tokio::task::spawn_blocking(move || {
        let h = net
            .call(
                &m,
                "network.websocket",
                json!({"url":format!("{origin}/echo")}),
            )
            .unwrap();
        net.call(
            &m,
            "network.write",
            json!({"handle":h["handle"],"data":"aGk=","text":true}),
        )
        .unwrap();
        assert_eq!(
            read(&net, &m, &h).unwrap(),
            json!({"data":"aGk=","text":true})
        );
    })
    .await
    .unwrap();
    task.await.unwrap();
}

#[cfg(unix)]
#[test]
fn local_sockets_need_their_own_exact_grant() {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().canonicalize().unwrap().join("test.sock");
    let server = UnixListener::bind(&socket).unwrap();
    let (net, m) = broker("localSocket", socket.to_str().unwrap());
    assert!(
        net.call(
            &m,
            "network.local",
            json!({"path":dir.path().join("other")})
        )
        .is_err()
    );
    let h = net
        .call(&m, "network.local", json!({"path":socket}))
        .unwrap();
    thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        client.write_all(b"hi").unwrap();
    });
    assert_eq!(read(&net, &m, &h).unwrap()["data"], "aGk=");
    assert_eq!(read(&net, &m, &h).unwrap()["done"], true);
}

#[test]
fn chunked_response_stops_at_the_limit_without_content_length() {
    use bay_plugins::network::{CHUNK, MAX_RESPONSE, decode};
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let (net, m) = broker("network", &url);
    thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        let mut request = [0; 4096];
        assert!(client.read(&mut request).unwrap() > 0);
        client
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .unwrap();
        let chunk = vec![0; CHUNK];
        for _ in 0..=MAX_RESPONSE / CHUNK as u64 {
            write!(client, "{CHUNK:x}\r\n").unwrap();
            client.write_all(&chunk).unwrap();
            client.write_all(b"\r\n").unwrap();
        }
        let _ = client.write_all(b"0\r\n\r\n");
    });
    let h = net.call(&m, "network.fetch", json!({"url":url})).unwrap();
    assert_eq!(read(&net, &m, &h).unwrap()["status"], 200);
    let mut total = 0;
    loop {
        match read(&net, &m, &h) {
            Ok(event) => {
                let bytes = decode(event["data"].as_str().unwrap()).unwrap();
                total += bytes.len() as u64;
                assert!(total <= MAX_RESPONSE);
            }
            Err(error) => {
                assert_eq!(error, "Response too large");
                assert!(total > MAX_RESPONSE / 2);
                break;
            }
        }
    }
    assert_eq!(net.count(), 0);
}

#[test]
fn exits_with_its_control_pipe_and_refuses_bad_requests() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = Open::Tcp(server.local_addr().unwrap().to_string());
    let helper = |frame: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bay-plugin-network"))
            .arg("--internal-plugin-network")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(frame).unwrap();
        child
    };
    let mut frame = serde_json::to_vec(&BrokerCommand::Open { id: 1, open }).unwrap();
    frame.push(b'\n');
    let mut idle = helper(&frame);
    let _conn = server.accept().unwrap();
    assert!(idle.try_wait().unwrap().is_none());
    // wait() closes the pipe first.
    assert_eq!(idle.wait().unwrap().code(), Some(0));
    assert_eq!(helper(b"{}\n").wait().unwrap().code(), Some(1));
}

fn fetch_all(net: &Network, m: &Manifest, url: &str) -> Result<Vec<u8>, String> {
    let h = net.call(m, "network.fetch", json!({"url": url}))?;
    let status = read(net, m, &h)?;
    assert_eq!(status["status"], 200);
    let mut body = Vec::new();
    loop {
        let ev = read(net, m, &h)?;
        if ev["done"] == true {
            break;
        }
        if let Some(data) = ev["data"].as_str() {
            body.extend(bay_plugins::network::decode(data)?);
        }
    }
    Ok(body)
}

#[test]
fn persistent_broker_reuses_http_keep_alive_connections() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let stopped = Arc::new(AtomicBool::new(false));
    let stopped_bg = stopped.clone();
    let address = server.local_addr().unwrap();
    let listener = thread::spawn(move || {
        let mut workers = Vec::new();
        for stream in server.incoming().flatten() {
            if stopped_bg.load(Ordering::Acquire) {
                break;
            }
            workers.push(thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                loop {
                    let mut n = 0;
                    loop {
                        match stream.read(&mut buf[n..]) {
                            Ok(0) | Err(_) => return,
                            Ok(got) => {
                                n += got;
                                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == buf.len() {
                                    break;
                                }
                            }
                        }
                    }
                    if stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok")
                        .is_err()
                    {
                        return;
                    }
                }
            }));
        }
        let count = workers.len();
        for worker in workers {
            worker.join().unwrap();
        }
        count
    });

    let (net, m) = broker("network", &url);
    for _ in 0..10 {
        assert_eq!(fetch_all(&net, &m, &url).unwrap(), b"ok");
    }
    assert_eq!(net.count(), 0);
    // Persistent helper + reqwest::Client connection pool reuses a single TCP socket.
    drop(net);
    stopped.store(true, Ordering::Release);
    std::net::TcpStream::connect(address).unwrap();
    assert_eq!(listener.join().unwrap(), 1);
}

#[test]
fn multiplexes_concurrent_fetches_and_enforces_socket_limit() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        for (idx, mut stream) in server.incoming().flatten().take(10).enumerate() {
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let body = format!("reply-{idx}");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            });
        }
    });

    let (net, m) = broker("network", &url);
    let handles: Vec<_> = (0..10)
        .map(|_| net.call(&m, "network.fetch", json!({"url": url})).unwrap())
        .collect();
    assert_eq!(net.count(), 10);
    for h in handles {
        assert_eq!(read(&net, &m, &h).unwrap()["status"], 200);
        let data = read(&net, &m, &h).unwrap();
        let bytes = bay_plugins::network::decode(data["data"].as_str().unwrap()).unwrap();
        assert!(bytes.starts_with(b"reply-"));
        assert_eq!(read(&net, &m, &h).unwrap()["done"], true);
    }
    assert_eq!(net.count(), 0);

    // Bidirectional sockets remain capped at MAX_SOCKETS (4).
    let tcp_server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tcp_server.local_addr().unwrap().to_string();
    let (tcp_net, tcp_m) = broker("tcp", &addr);
    let _accept_thread = thread::spawn(move || {
        let mut held = Vec::new();
        for _ in 0..MAX_SOCKETS {
            if let Ok((s, _)) = tcp_server.accept() {
                held.push(s);
            }
        }
        thread::sleep(Duration::from_secs(2));
    });
    for _ in 0..MAX_SOCKETS {
        tcp_net
            .call(&tcp_m, "network.tcp", json!({"address": addr}))
            .unwrap();
    }
    assert_eq!(
        tcp_net
            .call(&tcp_m, "network.tcp", json!({"address": addr}))
            .unwrap_err(),
        "Too many network streams"
    );
    tcp_net.stop();
}

#[test]
fn dropped_connection_recovers_on_same_persistent_broker() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        // First connection sends headers promising 1000 bytes, then abruptly drops mid-body.
        let (mut broken, _) = server.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = broken.read(&mut buf);
        let _ = broken.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\npartial");
        drop(broken);
        // Second connection succeeds cleanly.
        let (mut ok, _) = server.accept().unwrap();
        let _ = ok.read(&mut buf);
        let _ = ok.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nrecovered");
    });

    let (net, m) = broker("network", &url);
    assert_eq!(
        fetch_all(&net, &m, &url).unwrap_err(),
        "Fetch stream failed"
    );
    assert_eq!(net.count(), 0);
    assert_eq!(fetch_all(&net, &m, &url).unwrap(), b"recovered");
    assert_eq!(net.count(), 0);
}

#[test]
fn slow_or_cancelled_stream_does_not_block_sibling_streams() {
    use bay_plugins::network::{CHUNK, STREAM_WINDOW};
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        for mut stream in server.incoming().flatten().take(3) {
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = std::str::from_utf8(&buf[..n]).unwrap_or("");
                if req.starts_with("GET /big ") {
                    let total_chunks = STREAM_WINDOW + 8;
                    let len = total_chunks * CHUNK;
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    );
                    let chunk = vec![b'A'; CHUNK];
                    for _ in 0..total_chunks {
                        if stream.write_all(&chunk).is_err() {
                            break;
                        }
                    }
                } else if req.starts_with("GET /fast ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfast",
                    );
                } else if req.starts_with("GET /after ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nafter",
                    );
                }
            });
        }
    });

    let (net, m) = broker("network", &url);
    let h1 = net
        .call(&m, "network.fetch", json!({"url": format!("{url}/big")}))
        .unwrap();
    // Give Stream 1 time to fill its credit window without reading it.
    thread::sleep(Duration::from_millis(50));
    // Stream 2 must complete without head-of-line blocking.
    assert_eq!(
        fetch_all(&net, &m, &format!("{url}/fast")).unwrap(),
        b"fast"
    );
    // Cancel Stream 1 cleanly without killing the broker.
    net.call(&m, "network.cancel", h1).unwrap();
    assert_eq!(net.count(), 0);
    // Stream 3 succeeds on the same broker.
    assert_eq!(
        fetch_all(&net, &m, &format!("{url}/after")).unwrap(),
        b"after"
    );
    assert_eq!(net.count(), 0);
}

#[cfg(unix)]
#[test]
fn crashed_helper_fails_inflight_streams_and_respawns_cleanly() {
    let slow_server = TcpListener::bind("127.0.0.1:0").unwrap();
    let slow_url = format!("http://{}", slow_server.local_addr().unwrap());
    let _slow_bg = thread::spawn(move || {
        if let Ok((mut s, _)) = slow_server.accept() {
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            // Hold open without replying until the helper is killed.
            thread::sleep(Duration::from_secs(5));
        }
    });

    let fast_server = TcpListener::bind("127.0.0.1:0").unwrap();
    let fast_url = format!("http://{}", fast_server.local_addr().unwrap());
    thread::spawn(move || {
        let (mut s, _) = fast_server.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf);
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nrespawned");
    });

    let m = manifest::check(
        &json!({
            "id": "crash-test",
            "name": "Crash Test",
            "version": "1.0.0",
            "manifestVersion": 2,
            "apiVersion": 1,
            "capabilities": [
                {"kind": "network", "scope": {"type": "origin", "origin": slow_url}},
                {"kind": "network", "scope": {"type": "origin", "origin": fast_url}}
            ]
        })
        .to_string(),
    )
    .unwrap();

    // Use a unique symlinked helper binary name so we only kill THIS test's helper child.
    let dir = tempfile::tempdir().unwrap();
    let unique_helper = dir.path().join("bay-plugin-network-crash-test");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_bay-plugin-network"), &unique_helper).unwrap();
    let net = Network::with_helper(unique_helper);

    let inflight = net
        .call(&m, "network.fetch", json!({"url": slow_url}))
        .unwrap();
    // Wait briefly for the helper to be running and kill only our unique symlinked child.
    let ppid = std::process::id().to_string();
    let mut killed = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let out = Command::new("pgrep")
            .args(["-P", &ppid, "-f", "bay-plugin-network-crash-test"])
            .output()
            .unwrap();
        let pids: Vec<u32> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect();
        if !pids.is_empty() {
            for pid in pids {
                let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
            }
            killed = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(killed, "expected spawned helper process");

    assert_eq!(
        read(&net, &m, &inflight).unwrap_err(),
        "Network helper stopped"
    );
    assert_eq!(net.count(), 0);
    // Next fetch automatically respawns a fresh healthy helper and succeeds!
    assert_eq!(fetch_all(&net, &m, &fast_url).unwrap(), b"respawned");
    assert_eq!(net.count(), 0);
}
