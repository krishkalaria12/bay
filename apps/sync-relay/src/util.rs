//! What every route shares: JSON answers, errors with a code, CORS and request bodies parsed at the door.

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

/// A request's JSON body, or `None` when it isn't JSON at all.
pub async fn read_body<T: serde::de::DeserializeOwned>(request: &mut Request) -> Option<T> {
    request.json::<T>().await.ok()
}
