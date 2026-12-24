//! Exercise the helper and its parent's real pipes, using loopback only.
use bay_plugins::{
    manifest::{self, Manifest},
    network::Open,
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
    let mut frame = serde_json::to_vec(&open).unwrap();
    frame.push(b'\n');
    let mut idle = helper(&frame);
    let _conn = server.accept().unwrap();
    assert!(idle.try_wait().unwrap().is_none());
    // wait() closes the pipe first.
    assert_eq!(idle.wait().unwrap().code(), Some(0));
    assert_eq!(helper(b"{}\n").wait().unwrap().code(), Some(1));
}
