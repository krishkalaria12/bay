//! What every route shares: JSON answers, errors with a code, CORS and request bodies parsed at the door.

use futures_util::{Stream, StreamExt};
use worker::*;

/// Bay on Windows and Linux syncs from its chrome://bay page, so the browser asks before each call. The relay can
/// answer any origin: every request carries its chain's bearer secret, never a cookie.
const CORS: [(&str, &str); 4] = [
    ("access-control-allow-origin", "*"),
    ("access-control-allow-methods", "GET, PUT, POST, DELETE"),
    (
        "access-control-allow-headers",
        "authorization, content-type",
    ),
    ("access-control-max-age", "86400"),
];

/// The answer to the browser's question before a call (a CORS preflight).
pub fn preflight() -> Result<Response> {
    let response = Response::empty()?.with_status(204);

    for (name, value) in CORS {
        response.headers().set(name, value)?;
    }

    Ok(response)
}

/// `response`, readable by a page of any origin. A response that came back from a `fetch` has immutable headers, so
/// the answer is rebuilt with the same status, headers and body.
pub fn readable_anywhere(response: Response) -> Result<Response> {
    let status = response.status_code();
    let headers = Headers::new();

    for (name, value) in response.headers().entries() {
        headers.append(&name, &value)?;
    }

    headers.set("access-control-allow-origin", "*")?;

    Ok(Response::from_body(response.body().clone())?
        .with_status(status)
        .with_headers(headers))
}

pub fn json<B: serde::Serialize>(body: &B) -> Result<Response> {
    json_with_status(body, 200)
}

pub fn json_with_status<B: serde::Serialize>(body: &B, status: u16) -> Result<Response> {
    Ok(Response::from_json(body)?.with_status(status))
}

pub fn fail(status: u16, code: &str, message: Option<&str>) -> Result<Response> {
    match message {
        Some(message) => json_with_status(
            &serde_json::json!({ "error": code, "message": message }),
            status,
        ),
        None => json_with_status(&serde_json::json!({ "error": code }), status),
    }
}

/// A 204 with no body.
pub fn empty() -> Result<Response> {
    Ok(Response::empty()?.with_status(204))
}

#[derive(Debug, PartialEq, Eq)]
pub enum BodyError {
    Bad,
    TooBig,
}

impl BodyError {
    pub fn response(self, detail: Option<&str>) -> Result<Response> {
        match self {
            Self::Bad => fail(400, "bad", detail),
            Self::TooBig => fail(413, "too-big", None),
        }
    }
}

async fn read_stream(
    mut stream: impl Stream<Item = Result<Vec<u8>>> + Unpin,
    limit: usize,
) -> std::result::Result<Vec<u8>, BodyError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| BodyError::Bad)?;
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(BodyError::TooBig);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Caps the actual streamed bytes, including requests with no trustworthy Content-Length.
pub async fn read_bytes(
    request: &mut Request,
    limit: usize,
) -> std::result::Result<Vec<u8>, BodyError> {
    let stream = request.stream().map_err(|_| BodyError::Bad)?;
    read_stream(stream, limit).await
}

pub async fn read_body<T: serde::de::DeserializeOwned>(
    request: &mut Request,
    limit: usize,
) -> std::result::Result<T, BodyError> {
    let bytes = read_bytes(request, limit).await?;
    serde_json::from_slice(&bytes).map_err(|_| BodyError::Bad)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use futures_util::{FutureExt, stream};

    use super::*;

    #[test]
    fn body_limit_accepts_the_exact_boundary_and_stops_at_the_first_oversized_chunk() {
        let chunks = [Ok(vec![1, 2]), Ok(vec![3, 4])];
        assert_eq!(
            read_stream(stream::iter(chunks), 4).now_or_never().unwrap(),
            Ok(vec![1, 2, 3, 4])
        );

        let read = Cell::new(0);
        let chunks = stream::iter([Ok(vec![1, 2]), Ok(vec![3, 4, 5]), Ok(vec![6])]).inspect(|_| {
            read.set(read.get() + 1);
        });
        assert_eq!(
            read_stream(chunks, 4).now_or_never().unwrap(),
            Err(BodyError::TooBig)
        );
        assert_eq!(read.get(), 2);
    }
}
