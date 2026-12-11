//! The pairing boxes: how a new device gets the chain's key from one already syncing, after Yab's
//! (sync-server/src/pairing.ts, Apache-2.0). The new device posts its one-time public key under a name stretched
//! from the code it shows; the device you type the code on reads that key, both screens show four digits worked out
//! from it, and once you say they match it seals the chain's key to it and puts the envelope back. The relay never
//! sees the code, only the name stretched from it, and can't open the envelope.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use worker::*;

use crate::chain::{params, text};
use crate::protocol::{self, BoxAnswer, Envelope, Wait};
use crate::util;

/// A box lives this long.
const TTL: i64 = 10 * 60 * 1000;

/// Reads that carry the envelope away; reading the public key alone is free.
const MAX_READS: i64 = 20;

/// One address asking no faster than people pair: a hundred a minute is noise, not a device joining.
pub const HITS: i64 = 100;
pub const HITS_WINDOW: i64 = 60 * 1000;

/// A moment, as the storage API's alarm takes it: a timestamp, not an offset from now.
fn when(millis: i64) -> Result<ScheduledTime> {
    DateTime::<Utc>::from_timestamp_millis(millis)
        .map(ScheduledTime::from)
        .ok_or_else(|| Error::RustError(format!("{millis} is not a time")))
}

#[derive(Deserialize)]
struct HitRow {
    at: i64,
    n: i64,
}

#[derive(Deserialize)]
struct BoxName {
    /// Only whether a row came back matters; the column is read so the row deserialises.
    #[serde(rename = "box")]
    #[allow(dead_code)]
    name: String,
}

#[derive(Deserialize)]
struct BoxRow {
    #[serde(rename = "pub")]
    key: String,
    envelope: Option<String>,
    reads: i64,
    expires: i64,
}

#[derive(Deserialize)]
struct NextRow {
    at: Option<i64>,
}

// One instance holds every box: they're tiny and live minutes.
#[durable_object]
pub struct Pairing {
    state: State,
    #[allow(dead_code)]
    env: Env,
}

impl Pairing {
    fn create_tables(&self) -> Result<()> {
        let sql = self.state.storage().sql();

        sql.exec(
      "CREATE TABLE IF NOT EXISTS boxes (box TEXT PRIMARY KEY, pub TEXT NOT NULL, envelope TEXT, reads INTEGER NOT NULL DEFAULT 0, expires INTEGER NOT NULL)",
      None,
    )?;
        sql.exec("CREATE TABLE IF NOT EXISTS hits (ip TEXT PRIMARY KEY, at INTEGER NOT NULL, n INTEGER NOT NULL)", None)?;

        Ok(())
    }

    /// One address asking no faster than people pair.
    fn rate_limit(&self, request: &Request, now: i64) -> Result<Option<Response>> {
        let sql = self.state.storage().sql();
        let Some(ip) = request.headers().get("cf-connecting-ip")? else {
            return Ok(None);
        };

        if ip.len() > 64 {
            return Ok(None);
        }

        let hit = sql
            .exec(
                "SELECT at, n FROM hits WHERE ip = ?",
                params(vec![text(&ip)]),
            )?
            .to_array::<HitRow>()?
            .into_iter()
            .next();

        match hit {
            Some(hit) if now - hit.at < HITS_WINDOW => {
                if hit.n >= HITS {
                    return Ok(Some(util::fail(429, "later", None)?));
                }

                sql.exec(
                    "UPDATE hits SET n = n + 1 WHERE ip = ?",
                    params(vec![text(&ip)]),
                )?;
            }
            _ => {
                sql.exec(
          "INSERT INTO hits (ip, at, n) VALUES (?, ?, 1) ON CONFLICT (ip) DO UPDATE SET at = excluded.at, n = 1",
          params(vec![text(&ip), SqlStorageValue::Integer(now)]),
        )?;
            }
        }

        Ok(None)
    }

    /// When the next box dies, if any.
    fn next_expiry(&self) -> Result<Option<i64>> {
        let row = self
            .state
            .storage()
            .sql()
            .exec("SELECT MIN(expires) AS at FROM boxes", None)?
            .one::<NextRow>()?;

        Ok(row.at)
    }

    async fn clean_up_at(&self, at: i64) -> Result<()> {
        let current = self.state.storage().get_alarm().await?;

        if current.is_none_or(|current| current > at) {
            self.state.storage().set_alarm(when(at)?).await?;
        }

        Ok(())
    }
}

impl DurableObject for Pairing {
    fn new(state: State, env: Env) -> Self {
        let pairing = Self { state, env };

        let _ = pairing.create_tables();

        pairing
    }

    async fn fetch(&self, mut request: Request) -> Result<Response> {
        let sql = self.state.storage().sql();
        let now = Date::now().as_millis() as i64;

        sql.exec(
            "DELETE FROM boxes WHERE expires <= ?",
            params(vec![SqlStorageValue::Integer(now)]),
        )?;
        sql.exec(
            "DELETE FROM hits WHERE at <= ?",
            params(vec![SqlStorageValue::Integer(now - HITS_WINDOW)]),
        )?;

        if let Some(limited) = self.rate_limit(&request, now)? {
            return Ok(limited);
        }

        let path = request.path();

        // POST /v1/pair {box, pub}: a new device waits under its code. A live box belongs to whoever posted it first.
        if path == protocol::path::PAIR {
            if request.method() != Method::Post {
                return util::fail(405, "bad", None);
            }

            let body = match util::read_body::<Wait>(&mut request, protocol::MAX_WAIT_BODY).await {
                Ok(body) if body.valid() => body,
                Ok(_) => return util::fail(400, "bad", None),
                Err(error) => return error.response(None),
            };

            // The body may have taken minutes to arrive. Expiry and ownership start from the completed request.
            let now = Date::now().as_millis() as i64;
            sql.exec(
                "DELETE FROM boxes WHERE box = ? AND expires <= ?",
                params(vec![text(&body.at), SqlStorageValue::Integer(now)]),
            )?;

            if !sql
                .exec(
                    "SELECT box FROM boxes WHERE box = ?",
                    params(vec![text(&body.at)]),
                )?
                .to_array::<BoxName>()?
                .is_empty()
            {
                return util::fail(409, "taken", None);
            }

            sql.exec(
                "INSERT INTO boxes (box, pub, expires) VALUES (?, ?, ?)",
                params(vec![
                    text(&body.at),
                    text(&body.key),
                    SqlStorageValue::Integer(now + TTL),
                ]),
            )?;
            self.clean_up_at(now + TTL).await?;

            return util::empty();
        }

        let boxed = protocol::path::box_of(&path).unwrap_or("");

        if !protocol::is_box(boxed) {
            return util::fail(400, "bad", None);
        }

        let row = sql
            .exec(
                "SELECT pub, envelope, reads, expires FROM boxes WHERE box = ?",
                params(vec![text(boxed)]),
            )?
            .to_array::<BoxRow>()?
            .into_iter()
            .next();

        let Some(row) = row else {
            return util::fail(404, "not-found", None);
        };

        // GET /v1/pair/{box}: the waiting key, and the envelope once it's there.
        if request.method() == Method::Get {
            if row.envelope.is_none() {
                return util::json(&BoxAnswer {
                    key: row.key,
                    envelope: None,
                });
            }

            if row.reads >= MAX_READS {
                sql.exec("DELETE FROM boxes WHERE box = ?", params(vec![text(boxed)]))?;

                return util::fail(404, "not-found", None);
            }

            sql.exec(
                "UPDATE boxes SET reads = reads + 1 WHERE box = ?",
                params(vec![text(boxed)]),
            )?;

            return util::json(&BoxAnswer {
                key: row.key,
                envelope: row.envelope,
            });
        }

        // PUT /v1/pair/{box} {envelope}: the chain's key, sealed to the waiting key. Once.
        if request.method() == Method::Put {
            let body = match util::read_body::<Envelope>(&mut request, protocol::MAX_ENVELOPE_BODY)
                .await
            {
                Ok(body) if body.valid() => body,
                Ok(_) => return util::fail(400, "bad", None),
                Err(error) => return error.response(None),
            };

            // Only the first envelope for the originally observed, still-live box may win. A body read yields to
            // other writers, expiry and box reuse, so the pre-read snapshot cannot authorize this update alone.
            let now = Date::now().as_millis() as i64;
            let written = sql.exec(
                "UPDATE boxes SET envelope = ? WHERE box = ? AND pub = ? AND expires = ? AND expires > ? AND envelope IS NULL",
                params(vec![
                    text(&body.envelope), text(boxed), text(&row.key),
                    SqlStorageValue::Integer(row.expires), SqlStorageValue::Integer(now),
                ]),
            )?.rows_written();
            if written == 0 {
                let same_box = !sql.exec(
                    "SELECT box FROM boxes WHERE box = ? AND pub = ? AND expires = ? AND expires > ?",
                    params(vec![
                        text(boxed), text(&row.key), SqlStorageValue::Integer(row.expires),
                        SqlStorageValue::Integer(now),
                    ]),
                )?.to_array::<BoxName>()?.is_empty();
                return if same_box {
                    util::fail(409, "taken", None)
                } else {
                    util::fail(404, "not-found", None)
                };
            }

            return util::empty();
        }

        util::fail(405, "bad", None)
    }

    async fn alarm(&self) -> Result<Response> {
        let sql = self.state.storage().sql();

        sql.exec(
            "DELETE FROM boxes WHERE expires <= ?",
            params(vec![SqlStorageValue::Integer(
                Date::now().as_millis() as i64
            )]),
        )?;

        if let Some(next) = self.next_expiry()? {
            self.state.storage().set_alarm(when(next)?).await?;
        }

        Response::empty()
    }
}
