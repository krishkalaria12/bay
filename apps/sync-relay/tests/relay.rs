//! The relay as a device sees it, against a running `wrangler dev`: a chain claimed by its first write, files listed,
//! read and removed, other secrets turned away, and the pairing box's one envelope.
//!
//! ```sh
//! cd apps/sync-relay && pnpm dev          # or: npx wrangler dev
//! BAY_RELAY_URL=http://127.0.0.1:8787 cargo test --test relay -- --ignored
//! ```

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SCOPE: &str = "scopescopescopescopescope2";
const SECRET: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn base() -> String {
    std::env::var("BAY_RELAY_URL").unwrap_or_else(|_| "http://127.0.0.1:8787".to_owned())
}

/// A name no earlier run made, from the clock mixed with a counter.
fn random_text(length: usize, alphabet: &[u8]) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64;
    let mut state = now
        ^ NEXT
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        | 1;

    (0..length)
        .map(|_| {
            // xorshift64
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            alphabet[(state % alphabet.len() as u64) as usize] as char
        })
        .collect()
}

/// A chain's, a scope's or a file's name.
fn tag() -> String {
    random_text(26, b"abcdefghijklmnopqrstuvwxyz234567")
}

/// A file's name: "file" and a letter for its number, made a tag's length.
fn id(number: usize) -> String {
    let letter = b"abcdefghij"[number] as char;

    format!("file{letter}")
        .chars()
        .chain(std::iter::repeat('z'))
        .take(26)
        .collect()
}

struct Client;

impl Client {
    fn new() -> Self {
        Self
    }
}

struct Answer {
    status: u16,
    headers: HashMap<String, String>,
    body: Option<Value>,
}

fn parse_local_base() -> (String, u16) {
    let raw = base();
    let rest = raw
        .strip_prefix("http://")
        .expect("BAY_RELAY_URL must be http://");
    let authority = rest.split('/').next().unwrap();
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_owned(), p.parse::<u16>().unwrap()),
        None => (authority.to_owned(), 80),
    };
    (host, port)
}

fn read_chunked(reader: &mut BufReader<TcpStream>) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line).unwrap();
        let size_hex = size_line.trim().split(';').next().unwrap();
        let size = usize::from_str_radix(size_hex, 16).unwrap();
        if size == 0 {
            break;
        }
        let start = out.len();
        out.resize(start + size, 0);
        reader.read_exact(&mut out[start..]).unwrap();
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).unwrap();
    }
    out
}

fn call(
    _client: &Client,
    path: &str,
    method: &str,
    secret: Option<&str>,
    body: Option<Vec<u8>>,
) -> Answer {
    let (host, port) = parse_local_base();
    let mut stream = TcpStream::connect((host.as_str(), port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let payload = body.unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
        payload.len()
    )
    .unwrap();
    if let Some(secret) = secret {
        write!(stream, "Authorization: Bearer {secret}\r\n").unwrap();
    }
    stream.write_all(b"\r\n").unwrap();
    if !payload.is_empty() {
        stream.write_all(&payload).unwrap();
    }
    stream.flush().unwrap();

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }

    let bytes = if headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        read_chunked(&mut reader)
    } else if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
    {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).unwrap();
        buf
    } else {
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).unwrap();
        buf
    };

    let text = String::from_utf8(bytes).unwrap();
    Answer {
        status,
        headers,
        body: (!text.is_empty()).then(|| serde_json::from_str(&text).unwrap()),
    }
}

fn get(client: &Client, path: &str, secret: Option<&str>) -> Answer {
    call(client, path, "GET", secret, None)
}

fn put(client: &Client, chain: &str, id: &str, body: Vec<u8>, secret: &str) -> Answer {
    call(
        client,
        &format!("/v1/chains/{chain}/scopes/{SCOPE}/files/{id}"),
        "PUT",
        Some(secret),
        Some(body),
    )
}

fn post_json(client: &Client, path: &str, secret: Option<&str>, body: Value) -> Answer {
    call(
        client,
        path,
        "POST",
        secret,
        Some(body.to_string().into_bytes()),
    )
}

/// Holds an incomplete chunked body while another request changes its Durable Object.
/// These race fixtures run only against a local, disposable relay.
struct DelayedBody(TcpStream);

impl DelayedBody {
    fn start(method: &str, path: &str, secret: Option<&str>, prefix: &[u8]) -> Self {
        let (host, port) = parse_local_base();
        assert!(host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()));
        let mut stream = TcpStream::connect((host.as_str(), port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n").unwrap();
        if let Some(secret) = secret {
            write!(stream, "Authorization: Bearer {secret}\r\n").unwrap();
        }
        stream.write_all(b"\r\n").unwrap();
        let mut delayed = Self(stream);
        delayed.chunk(prefix);
        // Let the local Worker consume the prefix and suspend for the remainder of the body.
        std::thread::sleep(Duration::from_millis(100));
        delayed
    }

    fn chunk(&mut self, bytes: &[u8]) {
        write!(self.0, "{:x}\r\n", bytes.len()).unwrap();
        self.0.write_all(bytes).unwrap();
        self.0.write_all(b"\r\n").unwrap();
        self.0.flush().unwrap();
    }

    fn finish(mut self, suffix: &[u8]) -> u16 {
        self.chunk(suffix);
        self.0.write_all(b"0\r\n\r\n").unwrap();
        self.0.flush().unwrap();
        let mut status = String::new();
        BufReader::new(self.0).read_line(&mut status).unwrap();
        status.split_whitespace().nth(1).unwrap().parse().unwrap()
    }
}

#[test]
#[ignore = "needs an isolated local relay"]
fn a_delayed_read_cannot_read_a_chain_claimed_while_its_body_arrives() {
    let client = Client::new();
    let chain = tag();
    let file = tag();
    let delayed = DelayedBody::start(
        "POST",
        &format!("/v1/chains/{chain}/scopes/{SCOPE}/read"),
        Some(SECRET),
        format!("{{\"ids\":[\"{file}\"").as_bytes(),
    );
    assert_eq!(
        put(&client, &chain, &file, vec![1, 2, 3], OTHER).status,
        204
    );
    assert_eq!(delayed.finish(b"]}"), 403);
}

#[test]
#[ignore = "needs an isolated local relay"]
fn a_delayed_upload_cannot_write_after_a_chain_is_deleted_and_reclaimed() {
    let client = Client::new();
    let chain = tag();
    assert_eq!(put(&client, &chain, &tag(), vec![1], SECRET).status, 204);
    let delayed_file = tag();
    let delayed = DelayedBody::start(
        "PUT",
        &format!("/v1/chains/{chain}/scopes/{SCOPE}/files/{delayed_file}"),
        Some(SECRET),
        &[2],
    );
    assert_eq!(
        call(
            &client,
            &format!("/v1/chains/{chain}"),
            "DELETE",
            Some(SECRET),
            None
        )
        .status,
        204
    );
    let current_file = tag();
    assert_eq!(
        put(&client, &chain, &current_file, vec![3], OTHER).status,
        204
    );
    assert_eq!(delayed.finish(&[4]), 403);
    let listed = get(
        &client,
        &format!("/v1/chains/{chain}/scopes/{SCOPE}"),
        Some(OTHER),
    )
    .body
    .unwrap();
    assert_eq!(listed["ids"], json!([current_file]));
}

#[test]
#[ignore = "needs an isolated local relay"]
fn a_delayed_pairing_put_keeps_the_first_completed_envelope() {
    let client = Client::new();
    let boxed = random_text(64, b"0123456789abcdef");
    assert_eq!(
        post_json(
            &client,
            "/v1/pair",
            None,
            json!({"box": boxed, "pub":"key"})
        )
        .status,
        204
    );
    let path = format!("/v1/pair/{boxed}");
    let delayed = DelayedBody::start("PUT", &path, None, br#"{"envelope":"late"#);
    assert_eq!(
        call(
            &client,
            &path,
            "PUT",
            None,
            Some(br#"{"envelope":"first"}"#.to_vec())
        )
        .status,
        204
    );
    assert_eq!(delayed.finish(br#""}"#), 409);
    assert_eq!(get(&client, &path, None).body.unwrap()["envelope"], "first");
}

#[test]
#[ignore = "needs an isolated local relay"]
fn oversized_unknown_json_fields_are_refused_before_their_values_are_parsed() {
    let client = Client::new();
    let boxed = random_text(64, b"0123456789abcdef");
    let body = json!({"box": boxed, "pub":"key", "padding":"x".repeat(4096)});
    assert_eq!(post_json(&client, "/v1/pair", None, body).status, 413);
    assert_eq!(get(&client, &format!("/v1/pair/{boxed}"), None).status, 404);
}

#[test]
#[ignore = "needs a running relay: BAY_RELAY_URL=… cargo test --test relay -- --ignored"]
fn the_relay_as_a_device_sees_it() {
    let client = Client::new();
    let chain = tag();

    // Health: which protocol it speaks.
    let health = get(&client, "/v1/health", None);

    assert_eq!(health.status, 200);
    assert_eq!(health.body, Some(json!({ "ok": true, "v": 1 })));

    // A page of another origin is told it may call, and may read what comes back.
    let asked = call(
        &client,
        &format!("/v1/chains/{chain}"),
        "OPTIONS",
        None,
        None,
    );

    assert_eq!(asked.status, 204);
    assert_eq!(
        asked.headers.get("access-control-allow-origin").unwrap(),
        "*"
    );
    assert!(
        asked
            .headers
            .get("access-control-allow-headers")
            .unwrap()
            .contains("authorization")
    );
    assert_eq!(
        get(&client, &format!("/v1/chains/{chain}"), Some(SECRET))
            .headers
            .get("access-control-allow-origin")
            .unwrap(),
        "*"
    );

    // A chain doesn't exist until its first file, which claims it.
    assert_eq!(
        get(&client, &format!("/v1/chains/{chain}"), Some(SECRET)).status,
        404
    );
    assert_eq!(
        put(&client, &chain, &id(1), vec![1, 2, 3], SECRET).status,
        204
    );

    let state = get(&client, &format!("/v1/chains/{chain}"), Some(SECRET));

    assert_eq!(state.status, 200);
    assert_eq!(state.body, Some(json!({ "version": 1, "size": 3 })));

    // Another secret, or none, is turned away.
    assert_eq!(put(&client, &chain, &id(2), vec![1], OTHER).status, 403);
    assert_eq!(
        get(
            &client,
            &format!("/v1/chains/{chain}/scopes/{SCOPE}"),
            Some(OTHER)
        )
        .status,
        403
    );
    assert_eq!(
        get(&client, &format!("/v1/chains/{chain}/scopes/{SCOPE}"), None).status,
        401
    );

    // A fresh chain: a scope lists its files, reads them whole, and a retried write keeps the first.
    let chain = tag();
    let big: Vec<u8> = (0..2_500_000u32).map(|value| (value % 251) as u8).collect();

    assert_eq!(put(&client, &chain, &id(1), vec![7, 7], SECRET).status, 204);
    assert_eq!(
        put(&client, &chain, &id(2), big.clone(), SECRET).status,
        204
    );
    assert_eq!(put(&client, &chain, &id(1), vec![9], SECRET).status, 204);

    let listing = get(
        &client,
        &format!("/v1/chains/{chain}/scopes/{SCOPE}"),
        Some(SECRET),
    );

    assert_eq!(
        listing.body,
        Some(json!({ "ids": [id(1), id(2)], "version": 2 }))
    );

    let read = post_json(
        &client,
        &format!("/v1/chains/{chain}/scopes/{SCOPE}/read"),
        Some(SECRET),
        json!({ "ids": [id(2), id(1), id(3)] }),
    );
    let body = read.body.unwrap();
    let files = body["files"].as_array().unwrap();

    assert_eq!(
        files
            .iter()
            .map(|file| file["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
        vec![id(2), id(1)]
    );
    assert_eq!(
        Sha256::digest(STANDARD.decode(files[0]["data"].as_str().unwrap()).unwrap()),
        Sha256::digest(&big),
        "a file kept in parts is read back whole"
    );
    assert_eq!(
        STANDARD.decode(files[1]["data"].as_str().unwrap()).unwrap(),
        [7, 7]
    );
    assert_eq!(body["missing"], json!([id(3)]));

    post_json(
        &client,
        &format!("/v1/chains/{chain}/scopes/{SCOPE}/remove"),
        Some(SECRET),
        json!({ "ids": [id(1)] }),
    );

    assert_eq!(
        get(
            &client,
            &format!("/v1/chains/{chain}/scopes/{SCOPE}"),
            Some(SECRET)
        )
        .body,
        Some(json!({ "ids": [id(2)], "version": 3 }))
    );

    // A chain starts again once deleted.
    assert_eq!(
        call(
            &client,
            &format!("/v1/chains/{chain}"),
            "DELETE",
            Some(SECRET),
            None
        )
        .status,
        204
    );
    assert_eq!(
        get(&client, &format!("/v1/chains/{chain}"), Some(OTHER)).status,
        404
    );
    assert_eq!(put(&client, &chain, &id(1), vec![1], OTHER).status, 204);

    // Names that aren't tags are refused.
    assert_eq!(
        get(&client, "/v1/chains/NOT-A-TAG", Some(SECRET)).status,
        400
    );
    assert_eq!(put(&client, &tag(), "short", vec![1], SECRET).status, 404);

    // The pairing box holds a waiting key, takes one envelope and hands it over.
    let boxed = random_text(64, b"0123456789abcdef");

    assert_eq!(
        post_json(
            &client,
            "/v1/pair",
            None,
            json!({ "box": boxed, "pub": "key" })
        )
        .status,
        204
    );
    assert_eq!(
        post_json(
            &client,
            "/v1/pair",
            None,
            json!({ "box": boxed, "pub": "someone else" })
        )
        .status,
        409
    );
    assert_eq!(
        get(&client, &format!("/v1/pair/{boxed}"), None).body,
        Some(json!({ "pub": "key" }))
    );
    assert_eq!(
        call(
            &client,
            &format!("/v1/pair/{boxed}"),
            "PUT",
            None,
            Some(json!({ "envelope": "sealed" }).to_string().into_bytes())
        )
        .status,
        204
    );
    assert_eq!(
        call(
            &client,
            &format!("/v1/pair/{boxed}"),
            "PUT",
            None,
            Some(json!({ "envelope": "again" }).to_string().into_bytes())
        )
        .status,
        409
    );
    assert_eq!(
        get(&client, &format!("/v1/pair/{boxed}"), None).body,
        Some(json!({ "pub": "key", "envelope": "sealed" }))
    );

    // A box never given is unknown; one that isn't 64 hex characters is refused.
    assert_eq!(
        get(&client, &format!("/v1/pair/{}", "0".repeat(64)), None).status,
        404
    );
    assert_eq!(get(&client, "/v1/pair/short", None).status, 400);
}
