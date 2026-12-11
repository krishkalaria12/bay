//! Bay's encrypted sync format, one copy for every desktop and the phones: a chain's keys from its 32 random bytes,
//! the chain and scope tags that name its folders, sealed files, and the 24-word recovery phrase, checked against one
//! golden vector (`packages/sync/fixtures/golden.json`).

mod bytes;
mod keys;
mod phrase;
mod qr;

pub use bay_sync_protocol::is_tag;
pub use bytes::{base32, base64, base64url, from_base64};
pub use keys::{NONCE, SealError, SyncKeys, hkdf32, hmac_sha256, open_gcm, random_bytes, seal_gcm};
pub use phrase::{PHRASE_WORDS, PhraseProblem, phrase_entropy, phrase_words};
pub use qr::phrase_qr;
