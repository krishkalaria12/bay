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

/// A whole response: its status code and body. Stops at the end the headers announce: Bay's DevTools server keeps the
/// connection open even when asked to close it.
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

    while !is_complete(&raw) {
        let read = stream
            .read_buf(&mut raw)
            .await
            .map_err(|error| error.to_string())?;

        if read == 0 {
            break;
        }
    }

    parse_response(&raw)
}

/// Where the headers say the body ends.
enum BodyEnd {
    Chunked,
    Length(usize),
    Close,
}

struct Head {
    status: u16,
    body_start: usize,
    body_end: BodyEnd,
}

/// Reads the status line and headers, or `None` until all of them are in.
fn parse_head(raw: &[u8]) -> Option<Result<Head, String>> {
    let split = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.lines();
    let Some(status) = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
    else {
        return Some(Err("the response has no status".to_owned()));
    };
    let mut body_end = BodyEnd::Close;

    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();

            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.eq_ignore_ascii_case("chunked")
            {
                body_end = BodyEnd::Chunked;
            } else if name.eq_ignore_ascii_case("content-length")
                && !matches!(body_end, BodyEnd::Chunked)
                && let Ok(length) = value.parse()
            {
                body_end = BodyEnd::Length(length);
            }
        }
    }

    Some(Ok(Head {
        status,
        body_start: split + 4,
        body_end,
    }))
}

fn is_complete(raw: &[u8]) -> bool {
    match parse_head(raw) {
        None => false,
        Some(Err(_)) => true,
        Some(Ok(head)) => {
            let body = &raw[head.body_start..];

            match head.body_end {
                BodyEnd::Chunked => decode_chunked(body).is_ok(),
                BodyEnd::Length(length) => body.len() >= length,
                BodyEnd::Close => false,
            }
        }
    }
}

fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let head = parse_head(raw).ok_or_else(|| "the response has no headers".to_owned())??;
    let body = &raw[head.body_start..];
    let body = match head.body_end {
        BodyEnd::Chunked => decode_chunked(body)?,
        BodyEnd::Length(length) => body
            .get(..length)
            .ok_or_else(|| "the response was cut short".to_owned())?
            .to_vec(),
        BodyEnd::Close => body.to_vec(),
    };

    Ok((head.status, body))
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// Serves `parts` one after another and then holds the connection open, as Bay's DevTools server does.
    async fn get_from_open_server(
        parts: &'static [&'static str],
    ) -> Result<(u16, Vec<u8>), String> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).await.unwrap();
            for part in parts {
                stream.write_all(part.as_bytes()).await.unwrap();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            std::future::pending::<()>().await;
        });
        let answer = tokio::time::timeout(
            Duration::from_secs(5),
            get(&format!("http://127.0.0.1:{port}/bay/active")),
        )
        .await
        .expect("the answer is complete before the server closes");
        server.abort();
        answer
    }

    #[tokio::test]
    async fn returns_once_the_announced_length_is_in() {
        let answer = get_from_open_server(&[
            "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n",
            "\r\n{\"a\":",
            " true}",
        ])
        .await;

        assert_eq!(answer, Ok((200, b"{\"a\": true}".to_vec())));
    }

    #[tokio::test]
    async fn returns_once_the_last_chunk_is_in() {
        let answer = get_from_open_server(&[
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nab",
            "cd\r\n0\r\n\r\n",
        ])
        .await;

        assert_eq!(answer, Ok((200, b"abcd".to_vec())));
    }
}
