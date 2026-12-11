//! Bay's sync relay (README.md): `/v1/chains/{chain}/…` to that chain's object, `/v1/pair…` to the pairing boxes,
//! `/v1/health` for a device to tell whether the relay answers.

mod chain;
mod pairing;
mod protocol;
mod util;

use worker::*;

use crate::protocol as wire;

pub use crate::chain::{MAX_CHAIN, MAX_FILE};
pub use crate::pairing::{HITS, HITS_WINDOW};

/// The relay's protocol version: a device that speaks another says so instead of syncing.
pub const PROTOCOL: u64 = 1;

#[event(fetch)]
pub async fn fetch(request: Request, env: Env, _ctx: Context) -> Result<Response> {
    if request.method() == Method::Options {
        return util::preflight();
    }

    util::readable_anywhere(route(request, &env).await?)
}

async fn route(request: Request, env: &Env) -> Result<Response> {
    let path = request.path();

    if path == "/v1/health" && request.method() == Method::Get {
        return util::json(&serde_json::json!({ "ok": true, "v": PROTOCOL }));
    }

    if path == "/v1/pair" || path.starts_with("/v1/pair/") {
        return forward(env, "PAIRING", "pairing", request).await;
    }

    if let Some(chain) = wire::chain_of(&path) {
        if !wire::is_tag(chain) {
            return util::fail(400, "bad", Some("chain"));
        }

        return forward(env, "CHAIN", chain, request).await;
    }

    util::fail(404, "not-found", None)
}

/// `request`, answered by the object `binding` names for `name`.
async fn forward(env: &Env, binding: &str, name: &str, request: Request) -> Result<Response> {
    let namespace = env.durable_object(binding)?;
    let stub = namespace.id_from_name(name)?.get_stub()?;

    stub.fetch_with_request(request).await
}
