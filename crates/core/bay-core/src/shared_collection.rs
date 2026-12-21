//! Shared collections (@bay/core sharedCollection.ts): a folder, split or selection of links as a link to open in Bay,
//! `https://baybrowser.in/share/#<token>` or `bay://share/#<token>`. The token is the collection's JSON compressed as
//! lz-string's `compressToEncodedURIComponent` does, so links made by either app open in the other. Everything read is
//! checked: sizes, depth, HTTP(S) addresses that don't reach the local network, and a token that is the canonical
//! compression of its contents.

use std::net::Ipv6Addr;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::input::idn::punycode_decode;

const MAX_TOKEN_LENGTH: usize = 16_000;
const MAX_RAW_LENGTH: usize = 128_000;
const MAX_LINKS: usize = 500;
const MAX_ITEMS: usize = 1_000;
/// The collection is depth 0; its descendants may reach depth 12.
const MAX_DEPTH: usize = 12;
const MAX_TITLE_LENGTH: usize = 1_024;
const MAX_URL_LENGTH: usize = 8_192;
const WEBSITE_ORIGIN: &str = "https://baybrowser.in";
/// The site's old host: links shared before the move still open.
const WEBSITE_ORIGINS: [&str; 2] = [WEBSITE_ORIGIN, "https://bay.krishkalaria.in"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SharedItem {
    Link {
        title: String,
        url: String,
    },
    Folder {
        title: String,
        children: Vec<SharedItem>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CollectionKind {
    Folder,
    Split,
    Selection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedCollection {
    pub version: u8,
    pub kind: CollectionKind,
    pub title: String,
    pub children: Vec<SharedItem>,
}

/// Why a collection or token was refused, as sharedCollection.ts words it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Invalid shared collection: {0}")]
pub struct Invalid(pub String);

type Result<T> = std::result::Result<T, Invalid>;

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Invalid(message.into()))
}

/// A JS string's length: UTF-16 code units.
fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn sextet(byte: u8) -> Option<u32> {
    Some(match byte {
        b'A'..=b'Z' => u32::from(byte - b'A'),
        b'a'..=b'z' => u32::from(byte - b'a') + 26,
        b'0'..=b'9' => u32::from(byte - b'0') + 52,
        b'+' => 62,
        b'-' => 63,
        _ => return None,
    })
}

fn token_chars_valid(token: &str) -> bool {
    token.bytes().all(|b| sextet(b).is_some())
}

fn validate_token(token: &str) -> Result<()> {
    if token.is_empty() {
        return invalid("share token is empty or is not a string");
    }
    if token.len() > MAX_TOKEN_LENGTH {
        return invalid(format!("share token exceeds {MAX_TOKEN_LENGTH} characters"));
    }
    if !token_chars_valid(token) {
        return invalid("share token contains invalid characters");
    }
    Ok(())
}

/// lz-string has no limit on what it decompresses to: its codes are read here by their dictionary entries' lengths
/// alone, refusing oversized output before anything is built (checkDecompressedLength).
fn check_decompressed_length(token: &str) -> Result<()> {
    let bytes = token.as_bytes();
    let mut offset = 0usize;
    let mut read = |width: u32| -> Result<u64> {
        if offset + width as usize > bytes.len() * 6 {
            return invalid("compressed share token is truncated");
        }
        let mut value = 0u64;
        for bit in 0..width {
            let s = bytes
                .get(offset / 6)
                .copied()
                .and_then(sextet)
                .unwrap_or(u32::MAX);
            value += u64::from((s >> (5 - (offset % 6))) & 1) << bit;
            offset += 1;
        }
        Ok(value)
    };
    let first = read(2)?;
    if first == 2 {
        return Ok(());
    }
    if first > 1 {
        return invalid("compressed share token is malformed");
    }
    read(if first == 0 { 8 } else { 16 })?;
    let mut lengths: Vec<u64> = vec![0, 0, 0, 1];
    let mut previous = 1u64;
    let mut total = 1u64;
    let mut width = 3u32;
    let mut remaining = 4u64;
    loop {
        let mut code = read(width)?;
        if code == 2 {
            return Ok(());
        }
        if code == 0 || code == 1 {
            read(if code == 0 { 8 } else { 16 })?;
            code = lengths.len() as u64;
            lengths.push(1);
            remaining -= 1;
        }
        if remaining == 0 {
            remaining = 1 << width;
            width += 1;
        }
        let length = if code == lengths.len() as u64 {
            previous + 1
        } else {
            lengths.get(code as usize).copied().unwrap_or(0)
        };
        if length == 0 {
            return invalid("compressed share token is malformed");
        }
        total += length;
        if total > MAX_RAW_LENGTH as u64 {
            return invalid(format!(
                "decompressed data exceeds {MAX_RAW_LENGTH} characters"
            ));
        }
        lengths.push(previous + 1);
        previous = length;
        remaining -= 1;
        if remaining == 0 {
            remaining = 1 << width;
            width += 1;
        }
    }
}

// MARK: Addresses

fn is_private_ipv4([a, b, c, _]: [u32; 4]) -> bool {
    a == 0
        || a == 10
        || a == 127
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && ((b == 0 && c == 0) || b == 168))
        || (a == 198 && (b == 18 || b == 19))
        || a >= 224
}

fn parse_ipv4_part(part: &str) -> Option<u128> {
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        if hex.is_empty() {
            return Some(0);
        }
        hex.bytes()
            .all(|b| b.is_ascii_hexdigit())
            .then(|| u128::from_str_radix(hex, 16).ok())?
    } else if part.starts_with('0') {
        part.bytes()
            .all(|b| matches!(b, b'0'..=b'7'))
            .then(|| u128::from_str_radix(part, 8).ok())?
    } else if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
        part.parse().ok()
    } else {
        None
    }
}

/// The browser's numeric IPv4 forms (the URL standard's IPv4 parser), or None for a name.
fn ipv4(host: &str, path: &str) -> Result<Option<[u32; 4]>> {
    let parts: Vec<&str> = host.split('.').collect();
    let last_part = parts.last().copied().unwrap_or_default();
    let numeric_tail = (!last_part.is_empty() && last_part.bytes().all(|b| b.is_ascii_digit()))
        || last_part
            .strip_prefix("0x")
            .or_else(|| last_part.strip_prefix("0X"))
            .is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
    if !numeric_tail {
        return Ok(None);
    }
    let bad = || invalid(format!("{path} has an invalid HTTP(S) IPv4 address"));
    if parts.len() > 4 {
        return bad();
    }
    let Some(mut numbers) = parts
        .iter()
        .map(|p| parse_ipv4_part(p))
        .collect::<Option<Vec<_>>>()
    else {
        return bad();
    };
    let last = numbers.pop().unwrap_or(0);
    if numbers.iter().any(|&p| p > 255) || last >= 256u128.pow(4 - numbers.len() as u32) {
        return bad();
    }
    let address = numbers
        .iter()
        .enumerate()
        .fold(last, |total, (i, &p)| total + p * 256u128.pow(3 - i as u32))
        as u32;
    Ok(Some([
        address >> 24,
        (address >> 16) & 255,
        (address >> 8) & 255,
        address & 255,
    ]))
}

fn ipv6(host: &str, path: &str) -> Result<[u16; 8]> {
    host.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .and_then(|s| s.parse::<Ipv6Addr>().ok())
        .map(|addr| addr.segments())
        .ok_or_else(|| Invalid(format!("{path} has an invalid HTTP(S) IPv6 address")))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(text.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn is_private_host(hostname: &str, path: &str) -> Result<bool> {
    if hostname.starts_with('[') {
        let w = ipv6(hostname, path)?;
        if w[..5] == [0; 5] && w[5] == 0xffff {
            return Ok(is_private_ipv4([
                u32::from(w[6] >> 8),
                u32::from(w[6] & 255),
                u32::from(w[7] >> 8),
                u32::from(w[7] & 255),
            ]));
        }
        // Native global unicast only: transition ranges can embed local IPv4 addresses, and 2001::/23 is special-use.
        return Ok((w[0] & 0xe000) != 0x2000
            || w[0] == 0x2002
            || (w[0] == 0x2001 && w[1] < 0x0200));
    }
    let Some(host) = percent_decode(hostname) else {
        return invalid(format!("{path} has an invalid HTTP(S) hostname escape"));
    };
    // Conservative IDN checks rather than a platform's UTS 46: compatibility letters and dots are normalized first,
    // and characters browsers would silently drop are refused.
    let normalize = |label: &str| -> String {
        label
            .nfkc()
            .collect::<String>()
            .to_lowercase()
            .replace(['\u{3002}', '\u{ff0e}', '\u{ff61}'], ".")
    };
    let host = normalize(&host);
    let bad = || invalid(format!("{path} has an invalid HTTP(S) hostname"));
    if js_len(&host) > 254 || host.split('.').any(|l| js_len(l) > 63) {
        return bad();
    }
    let mut labels = Vec::new();
    for label in host.split('.') {
        match label.strip_prefix("xn--") {
            Some(code) => match punycode_decode(code) {
                Some(decoded) => labels.push(normalize(&decoded)),
                None => return invalid(format!("{path} has an invalid HTTP(S) IDN hostname")),
            },
            None => labels.push(label.to_owned()),
        }
    }
    let mut host = labels.join(".");
    if host.ends_with('.') {
        host.pop();
    }
    static CHARS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[^\p{L}\p{M}\p{N}_.-]|\p{Default_Ignorable_Code_Point}").unwrap()
    });
    if js_len(&host) > 253
        || CHARS.is_match(&host)
        || host.split('.').any(|l| l.is_empty() || js_len(l) > 63)
    {
        return bad();
    }
    if let Some(octets) = ipv4(&host, path)? {
        return Ok(is_private_ipv4(octets));
    }
    static LOCAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:^|\.)(?:localhost|localdomain|local|lan|internal|intranet|corp|home|home\.arpa)$",
        )
        .unwrap()
    });
    Ok(!host.contains('.') || LOCAL.is_match(&host))
}

fn validate_url(value: &str, path: &str) -> Result<()> {
    if value.is_empty() {
        return invalid(format!("{path} must be a nonempty HTTP(S) URL"));
    }
    if js_len(value) > MAX_URL_LENGTH {
        return invalid(format!("{path} exceeds {MAX_URL_LENGTH} characters"));
    }
    let lower = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://"))
        || value
            .chars()
            .any(|c| c.is_whitespace() || c == '\\' || (c as u32) < 32 || c as u32 == 127)
    {
        return invalid(format!("{path} must be an absolute HTTP(S) URL"));
    }
    let rest = &value[value.find("://").map_or(0, |i| i + 3)..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return invalid(format!("{path} must not contain credentials"));
    }
    static AUTHORITY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\[[^\]]+\]|[^:]+)(?::([0-9]+))?$").unwrap());
    let Some(parts) = AUTHORITY.captures(authority) else {
        return invalid(format!("{path} must be a valid absolute HTTP(S) URL"));
    };
    if parts
        .get(2)
        .is_some_and(|port| port.as_str().parse::<u16>().is_err())
    {
        return invalid(format!("{path} must be a valid absolute HTTP(S) URL"));
    }
    if is_private_host(&parts[1], path)? {
        return invalid(format!(
            "{path} must not target localhost, a private network, or a local hostname"
        ));
    }
    Ok(())
}

fn check_title(value: &str, path: &str) -> Result<()> {
    if js_len(value) > MAX_TITLE_LENGTH {
        return invalid(format!("{path} exceeds {MAX_TITLE_LENGTH} characters"));
    }
    Ok(())
}

/// Validates a collection's bounds and addresses, returning its total link count.
fn validate(collection: &SharedCollection) -> Result<usize> {
    if collection.version != 1 {
        return invalid("unsupported version; expected version 1");
    }
    check_title(&collection.title, "collection.title")?;
    let (mut items, mut links) = (0usize, 0usize);
    fn walk(
        list: &[SharedItem],
        depth: usize,
        path: &str,
        items: &mut usize,
        links: &mut usize,
    ) -> Result<()> {
        if *items + list.len() > MAX_ITEMS {
            return invalid(format!("collection exceeds {MAX_ITEMS} items"));
        }
        for (index, item) in list.iter().enumerate() {
            if depth > MAX_DEPTH {
                return invalid(format!("collection exceeds depth {MAX_DEPTH}"));
            }
            *items += 1;
            if *items > MAX_ITEMS {
                return invalid(format!("collection exceeds {MAX_ITEMS} items"));
            }
            let item_path = format!("{path}[{index}]");
            match item {
                SharedItem::Link { title, url } => {
                    check_title(title, &format!("{item_path}.title"))?;
                    *links += 1;
                    if *links > MAX_LINKS {
                        return invalid(format!("collection exceeds {MAX_LINKS} links"));
                    }
                    validate_url(url, &format!("{item_path}.url"))?;
                }
                SharedItem::Folder { title, children } => {
                    check_title(title, &format!("{item_path}.title"))?;
                    walk(
                        children,
                        depth + 1,
                        &format!("{item_path}.children"),
                        items,
                        links,
                    )?;
                }
            }
        }
        Ok(())
    }
    walk(
        &collection.children,
        1,
        "collection.children",
        &mut items,
        &mut links,
    )?;
    Ok(links)
}

/// The collection as a share token (encodeSharedCollection).
pub fn encode(collection: &SharedCollection) -> Result<String> {
    validate(collection)?;
    let raw = serde_json::to_string(collection).map_err(|e| Invalid(e.to_string()))?;
    if js_len(&raw) > MAX_RAW_LENGTH {
        return invalid(format!(
            "serialized data exceeds {MAX_RAW_LENGTH} characters"
        ));
    }
    let token = lz_str::compress_to_encoded_uri_component(raw.as_str());
    if token.len() > MAX_TOKEN_LENGTH {
        return invalid(format!(
            "share token exceeds {MAX_TOKEN_LENGTH} characters; share fewer links"
        ));
    }
    Ok(token)
}

/// The collection a token holds, checked (decodeSharedCollection).
pub fn decode(token: &str) -> Result<SharedCollection> {
    validate_token(token)?;
    check_decompressed_length(token)?;
    let raw = lz_str::decompress_from_encoded_uri_component(token)
        .filter(|units| !units.is_empty())
        .and_then(|units| String::from_utf16(&units).ok())
        .filter(|raw| lz_str::compress_to_encoded_uri_component(raw.as_str()) == token);
    let Some(raw) = raw else {
        return invalid("compressed share token is malformed or noncanonical");
    };
    let collection: SharedCollection = serde_json::from_str(&raw)
        .map_err(|_| Invalid("decompressed data is not valid JSON".into()))?;
    validate(&collection)?;
    Ok(collection)
}

/// The website's link for the collection (sharedCollectionUrl).
pub fn web_url(collection: &SharedCollection) -> Result<String> {
    Ok(format!("{WEBSITE_ORIGIN}/share/#{}", encode(collection)?))
}

/// The app's own link for a token, once it decodes (sharedCollectionAppUrl).
pub fn app_url(token: &str) -> Result<String> {
    decode(token)?;
    Ok(format!("bay://share/#{token}"))
}

/// The token in a share link, website's or app's, unchecked: decode validates it (sharedCollectionToken). Scheme and
/// host are matched without case; the path and token exactly.
pub fn token_of(url: &str) -> Option<&str> {
    let longest = WEBSITE_ORIGINS.iter().map(|o| o.len()).max().unwrap_or(0);
    if url.len() > longest + 8 + MAX_TOKEN_LENGTH {
        return None;
    }
    let hash = url.find('#')?;
    let base = &url[..hash];
    let website = WEBSITE_ORIGINS.iter().any(|origin| {
        base.get(..origin.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(origin))
            && matches!(&base[origin.len()..], "/share" | "/share/")
    });
    if !website && !base.eq_ignore_ascii_case("bay://share/") {
        return None;
    }
    let token = &url[hash + 1..];
    (!token.is_empty() && token.len() <= MAX_TOKEN_LENGTH && token_chars_valid(token))
        .then_some(token)
}

/// How many links the collection holds, folders' included (sharedLinkCount).
pub fn link_count(collection: &SharedCollection) -> Result<usize> {
    validate(collection)
}
