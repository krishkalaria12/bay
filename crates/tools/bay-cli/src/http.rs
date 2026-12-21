//! A plain HTTP GET to Bay on 127.0.0.1: `/json/version` for `--port`, and the active-target probe.

use reqwest::Client;
use url::Url;

/// Fetches and parses a loopback JSON document.
pub async fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let (status, body) = get(url).await?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

/// A whole response: its status code and body.
pub async fn get(url: &str) -> Result<(u16, Vec<u8>), String> {
    let parsed = Url::parse(url).map_err(|e| e.to_string())?;
    if parsed.scheme() != "http" {
        return Err(format!("{} isn't http", parsed.scheme()));
    }
    let response = Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?
        .get(parsed)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response.bytes().await.map_err(|e| e.to_string())?;
    Ok((status, body.to_vec()))
}
