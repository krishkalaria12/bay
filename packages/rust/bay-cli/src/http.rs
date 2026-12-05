//! A plain HTTP GET to Bay on 127.0.0.1: `/json/version` for `--port`, and the active-target probe. No TLS: the
//! command only ever talks to a loopback DevTools server.

use url::Url;

/// Fetches and parses a loopback JSON document.
pub async fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let (status, body) = get(url).await?;

    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }

    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

/// A whole response: its status code and body.
pub async fn get(url: &str) -> Result<(u16, Vec<u8>), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let parsed = Url::parse(url).map_err(|error| error.to_string())?;

    if parsed.scheme() != "http" {
        return Err(format!("{} isn't http", parsed.scheme()));
    }

    let host = parsed.host_str().unwrap_or("127.0.0.1");
    let port = parsed.port_or_known_default().unwrap_or(80);
    let mut stream = tokio::net::TcpStream::connect((host, port))
        .await
        .map_err(|error| error.to_string())?;

    let mut path = parsed.path().to_owned();

    if let Some(query) = parsed.query() {
        path.push('?');
        path.push_str(query);
    }

    let host_header = match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };

    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );

    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| error.to_string())?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .map_err(|error| error.to_string())?;

    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "the response has no headers".to_owned())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = &raw[split + 4..];
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "the response has no status".to_owned())?;
    let mut chunked = false;
    let mut length = None;

    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();

            if name == "transfer-encoding" && value.eq_ignore_ascii_case("chunked") {
                chunked = true;
            }

            if name == "content-length" {
                length = value.parse::<usize>().ok();
            }
        }
    }

    let body = if chunked {
        decode_chunked(body)?
    } else if let Some(length) = length {
        body.get(..length).unwrap_or(body).to_vec()
    } else {
        body.to_vec()
    };

    Ok((status, body))
}

fn decode_chunked(mut body: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();

    loop {
        let line_end = body
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| "a chunk has no size line".to_owned())?;
        let size = usize::from_str_radix(String::from_utf8_lossy(&body[..line_end]).trim(), 16)
            .map_err(|error| error.to_string())?;

        body = &body[line_end + 2..];

        if size == 0 {
            return Ok(out);
        }

        let chunk = body
            .get(..size)
            .ok_or_else(|| "a chunk was cut short".to_owned())?;

        out.extend_from_slice(chunk);
        body = body.get(size + 2..).unwrap_or_default();
    }
}
