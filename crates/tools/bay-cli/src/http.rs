//! A plain HTTP GET to Bay on 127.0.0.1: `/json/version` for `--port`, and the active-target probe. No TLS: the
//! command only ever talks to a loopback DevTools server.

use tokio::io::{self, AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use url::{Position, Url};

/// Fetches and parses a loopback JSON document.
pub async fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let (status, body) = get(url).await?;

    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }

    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

/// Read one response. Bay's DevTools server may leave the connection open after the body.
pub async fn get(url: &str) -> Result<(u16, Vec<u8>), String> {
    let parsed = Url::parse(url).map_err(|error| error.to_string())?;
    if parsed.scheme() != "http" {
        return Err(format!("{} isn't http", parsed.scheme()));
    }
    let host = parsed.host_str().ok_or("missing host")?;
    let port = parsed.port_or_known_default().unwrap_or(80);
    let mut stream = tokio::net::TcpStream::connect((host, port))
        .await
        .map_err(|error| error.to_string())?;
    let path = &parsed[Position::BeforePath..Position::AfterQuery];
    let authority = &parsed[Position::BeforeHost..Position::AfterPort];
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {authority}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    read_response(BufReader::new(stream))
        .await
        .map_err(|error| error.to_string())
}

async fn read_response(mut stream: impl AsyncBufRead + Unpin) -> io::Result<(u16, Vec<u8>)> {
    // Parse headers once, retaining any buffered body bytes for the chosen framing.
    let mut head = Vec::new();
    let mut lines = 0;
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read_until(b'\n', &mut head).await? == 0 {
            return Err(io::Error::other("the response has no headers"));
        }
        lines += 1;
    }
    let mut headers = vec![httparse::EMPTY_HEADER; lines];
    let mut response = httparse::Response::new(&mut headers);
    if response
        .parse(&head)
        .map_err(io::Error::other)?
        .is_partial()
    {
        return Err(io::Error::other("incomplete HTTP response"));
    }
    let status = response
        .code
        .ok_or_else(|| io::Error::other("the response has no status"))?;
    let mut body = Vec::new();
    if response.headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("transfer-encoding") && h.value.eq_ignore_ascii_case(b"chunked")
    }) {
        read_chunks(&mut stream, &mut body).await?;
    } else if let Some(header) = response
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-length"))
    {
        let length = std::str::from_utf8(header.value)
            .map_err(io::Error::other)?
            .parse()
            .map_err(io::Error::other)?;
        append_exact(&mut stream, length, &mut body).await?;
    } else {
        stream.read_to_end(&mut body).await?;
    }
    Ok((status, body))
}

async fn read_chunks(
    stream: &mut (impl AsyncBufRead + Unpin),
    body: &mut Vec<u8>,
) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        stream.read_until(b'\n', &mut line).await?;
        // httparse also accepts an empty size as zero. Require an explicit hex digit.
        if !line.first().is_some_and(u8::is_ascii_hexdigit) {
            return Err(io::Error::other("invalid chunk size"));
        }
        let httparse::Status::Complete((_, size)) = httparse::parse_chunk_size(&line)
            .map_err(|_| io::Error::other("invalid chunk size"))?
        else {
            return Err(io::Error::other("a chunk has no size line"));
        };
        if size == 0 {
            return Ok(());
        }
        append_exact(stream, size, body).await?;
        let mut end = [0; 2];
        stream.read_exact(&mut end).await?;
        if &end != b"\r\n" {
            return Err(io::Error::other("invalid chunk delimiter"));
        }
    }
}

// Grow the buffer only as bytes arrive, even if the announced size is huge.
async fn append_exact(
    stream: &mut (impl AsyncBufRead + Unpin),
    size: u64,
    body: &mut Vec<u8>,
) -> io::Result<()> {
    if stream.take(size).read_to_end(body).await? as u64 != size {
        return Err(io::Error::other("the response was cut short"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    async fn serve(
        parts: &'static [&'static str],
        keep_open: bool,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = String::new();
            let mut reader = tokio::io::BufReader::new(&mut stream);
            while !request.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut request).await.unwrap() > 0);
            }
            for part in parts {
                stream.write_all(part.as_bytes()).await.unwrap();
                if keep_open {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            if keep_open {
                std::future::pending::<()>().await;
            }
            request
        });
        (format!("http://127.0.0.1:{port}/bay/active"), server)
    }

    /// Bay's DevTools server can keep the connection open even when asked to close it.
    async fn get_from_open_server(
        parts: &'static [&'static str],
    ) -> Result<(u16, Vec<u8>), String> {
        let (url, server) = serve(parts, true).await;
        let answer = tokio::time::timeout(Duration::from_secs(5), get(&url))
            .await
            .expect("the answer is complete before the server closes");
        server.abort();
        answer
    }

    #[tokio::test]
    async fn sends_the_query_without_url_credentials_or_fragment() {
        let (url, server) = serve(
            &["HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"ok\":true}"],
            false,
        )
        .await;
        let url = url.replace("http://", "http://user:password@");
        let body = get_json(&format!("{url}?token=a%2Bb#local")).await.unwrap();
        assert_eq!(body["ok"], true);
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /bay/active?token=a%2Bb HTTP/1.1\r\n"));
        let headers = request.to_ascii_lowercase();
        assert!(headers.contains("\r\naccept: application/json\r\n"));
        assert!(headers.contains("\r\nconnection: close\r\n"));
        assert!(!headers.contains("authorization:"));
    }

    #[tokio::test]
    async fn probes_only_use_plain_http_and_do_not_follow_redirects() {
        assert_eq!(
            get("https://localhost/").await.unwrap_err(),
            "https isn't http"
        );
        let (url, server) = serve(
            &["HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n"],
            false,
        )
        .await;
        assert_eq!(get_json(&url).await.unwrap_err(), "HTTP 302");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_truncated_responses_and_keeps_tokens_out_of_errors() {
        let (url, server) =
            serve(&["HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nabc"], false).await;
        let url = format!("{url}?token=private-value");
        let error = get(&url).await.unwrap_err();
        assert!(!error.contains("private-value"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn chunked_bodies_take_precedence_and_require_complete_chunks() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\ntransfer-encoding: Chunked\r\n\r\n1\r\na\r\n2\r\nbc\r\n0\r\n\r\n";
        assert_eq!(
            read_response(&response[..]).await.unwrap(),
            (200, b"abc".to_vec())
        );
        for tail in [
            "",
            "abc",
            "\r\n",
            ";ext\r\n",
            "bad-size\r\n",
            "3\r\nab",
            "1\r\naxx0\r\n\r\n",
        ] {
            let data = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{tail}");
            assert!(read_response(data.as_bytes()).await.is_err(), "{tail:?}");
        }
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
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4;part=1\r\nab",
            "cd\r\n0\r\n\r\n",
        ])
        .await;

        assert_eq!(answer, Ok((200, b"abcd".to_vec())));
    }
}
