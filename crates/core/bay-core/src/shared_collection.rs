//! Shared collections (@bay/core sharedCollection.ts): a folder, split or selection of links as a link to open in Bay,
//! `https://baybrowser.in/share/#<token>` or `bay://share/#<token>`. The token is the collection's JSON compressed as
//! lz-string's `compressToEncodedURIComponent` does, so links made by either app open in the other. Everything read is
//! checked: sizes, depth, HTTP(S) addresses that don't reach the local network, and a token that is the canonical
//! compression of its contents.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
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
const URI_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CollectionKind {
    Folder,
    Split,
    Selection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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

fn token_chars_valid(token: &str) -> bool {
    token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-')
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

fn sextet(token: &[u8], index: usize) -> u32 {
    token
        .get(index)
        .and_then(|c| URI_ALPHABET.iter().position(|a| a == c))
        .map_or(u32::MAX, |p| p as u32)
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
            let s = sextet(bytes, offset / 6);
            // JS's indexOf gives -1 for a character outside the alphabet; validate_token ran first.
            let s = if s == u32::MAX { 0xffff_ffff } else { s };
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

// MARK: lz-string (compressToEncodedURIComponent, decompressFromEncodedURIComponent), over UTF-16 code units as JS's

/// Six bits a character, written low bit first as lz-string's `_compress` does.
struct Bits {
    out: Vec<u8>,
    value: u32,
    position: u32,
}

impl Bits {
    fn bit(&mut self, bit: u32) {
        self.value = (self.value << 1) | bit;
        if self.position == 5 {
            self.position = 0;
            self.out.push(URI_ALPHABET[self.value as usize]);
            self.value = 0;
        } else {
            self.position += 1;
        }
    }

    fn bits(&mut self, mut value: u32, count: u32) {
        for _ in 0..count {
            self.bit(value & 1);
            value >>= 1;
        }
    }

    fn finish(mut self) -> String {
        loop {
            self.value <<= 1;
            if self.position == 5 {
                self.out.push(URI_ALPHABET[self.value as usize]);
                break;
            }
            self.position += 1;
        }
        String::from_utf8(self.out).unwrap_or_default()
    }
}

struct Compressor {
    bits: Bits,
    dictionary: std::collections::HashMap<Vec<u16>, u32>,
    to_create: std::collections::HashSet<Vec<u16>>,
    enlarge_in: u32,
    dict_size: u32,
    num_bits: u32,
}

impl Compressor {
    fn grow(&mut self) {
        self.enlarge_in -= 1;
        if self.enlarge_in == 0 {
            self.enlarge_in = 1 << self.num_bits;
            self.num_bits += 1;
        }
    }

    fn emit(&mut self, w: &[u16]) {
        if self.to_create.remove(w) {
            let c = u32::from(w[0]);
            if c < 256 {
                self.bits.bits(0, self.num_bits);
                self.bits.bits(c, 8);
            } else {
                self.bits.bits(1, self.num_bits);
                self.bits.bits(c, 16);
            }
            self.grow();
        } else {
            let code = self.dictionary[w];
            self.bits.bits(code, self.num_bits);
        }
        self.grow();
    }
}

fn compress(input: &[u16]) -> String {
    let mut z = Compressor {
        bits: Bits {
            out: Vec::new(),
            value: 0,
            position: 0,
        },
        dictionary: Default::default(),
        to_create: Default::default(),
        enlarge_in: 2,
        dict_size: 3,
        num_bits: 2,
    };
    let mut w: Vec<u16> = Vec::new();
    for &c in input {
        let key = vec![c];
        if !z.dictionary.contains_key(&key) {
            z.dictionary.insert(key.clone(), z.dict_size);
            z.dict_size += 1;
            z.to_create.insert(key);
        }
        let mut wc = w.clone();
        wc.push(c);
        if z.dictionary.contains_key(&wc) {
            w = wc;
        } else {
            z.emit(&w);
            z.dictionary.insert(wc, z.dict_size);
            z.dict_size += 1;
            w = vec![c];
        }
    }
    if !w.is_empty() {
        z.emit(&w);
    }
    let num_bits = z.num_bits;
    z.bits.bits(2, num_bits);
    z.bits.finish()
}

/// lz-string's `_decompress` reading six bits a character (reset value 32).
struct Reader<'a> {
    bytes: &'a [u8],
    value: u32,
    position: u32,
    index: usize,
}

impl Reader<'_> {
    fn bits(&mut self, count: u32) -> u32 {
        let mut bits = 0u32;
        let mut power = 1u32;
        for _ in 0..count {
            let set = self.value & self.position;
            self.position >>= 1;
            if self.position == 0 {
                self.position = 32;
                let next = sextet(self.bytes, self.index);
                self.value = if next == u32::MAX { 0 } else { next };
                self.index += 1;
            }
            if set > 0 {
                bits |= power;
            }
            power = power.wrapping_shl(1);
        }
        bits
    }
}

fn decompress(token: &str) -> Option<Vec<u16>> {
    let bytes = token.as_bytes();
    let first = sextet(bytes, 0);
    if first == u32::MAX {
        return None;
    }
    let mut r = Reader {
        bytes,
        value: first,
        position: 32,
        index: 1,
    };
    let mut dictionary: Vec<Vec<u16>> = vec![vec![0], vec![1], vec![2]];
    let mut enlarge_in = 4u32;
    let mut num_bits = 3u32;
    let c = match r.bits(2) {
        0 => r.bits(8) as u16,
        1 => r.bits(16) as u16,
        _ => return Some(Vec::new()),
    };
    dictionary.push(vec![c]);
    let mut w = vec![c];
    let mut result = vec![c];
    loop {
        if r.index > bytes.len() {
            return None;
        }
        let mut code = r.bits(num_bits) as usize;
        match code {
            0 | 1 => {
                let c = r.bits(if code == 0 { 8 } else { 16 }) as u16;
                dictionary.push(vec![c]);
                code = dictionary.len() - 1;
                enlarge_in -= 1;
            }
            2 => return Some(result),
            _ => {}
        }
        if enlarge_in == 0 {
            enlarge_in = 1 << num_bits;
            num_bits += 1;
        }
        let entry = if code < dictionary.len() {
            dictionary[code].clone()
        } else if code == dictionary.len() {
            let mut e = w.clone();
            e.push(w[0]);
            e
        } else {
            return None;
        };
        result.extend_from_slice(&entry);
        let mut next = w.clone();
        next.push(entry[0]);
        dictionary.push(next);
        enlarge_in -= 1;
        w = entry;
        if enlarge_in == 0 {
            enlarge_in = 1 << num_bits;
            num_bits += 1;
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

/// The browser's numeric IPv4 forms (the URL standard's IPv4 parser), or None for a name.
fn ipv4(host: &str, path: &str) -> Result<Option<[u32; 4]>> {
    static LAST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:[0-9]+|0x[0-9a-f]*)$").unwrap());
    static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^0x[0-9a-f]*$").unwrap());
    static OCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^0[0-7]*$").unwrap());
    static DEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:0|[1-9][0-9]*)$").unwrap());
    let parts: Vec<&str> = host.split('.').collect();
    if !LAST.is_match(parts.last().copied().unwrap_or_default()) {
        return Ok(None);
    }
    let bad = || invalid(format!("{path} has an invalid HTTP(S) IPv4 address"));
    if parts.len() > 4 {
        return bad();
    }
    let mut numbers = Vec::new();
    for part in &parts {
        let n = if HEX.is_match(part) {
            u128::from_str_radix(if part.len() > 2 { &part[2..] } else { "0" }, 16).ok()
        } else if OCT.is_match(part) {
            u128::from_str_radix(part, 8).ok()
        } else if DEC.is_match(part) {
            part.parse::<u128>().ok()
        } else {
            None
        };
        match n {
            Some(n) => numbers.push(n),
            None => return bad(),
        }
    }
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

fn ipv6(host: &str, path: &str) -> Result<[u32; 8]> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{1,4}$").unwrap());
    static DOTTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:0|[1-9][0-9]{0,2})$").unwrap());
    let bad = || invalid(format!("{path} has an invalid HTTP(S) IPv6 address"));
    let Some(address) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) else {
        return bad();
    };
    let mut address = address.to_owned();
    if address.contains('.') {
        let colon = address.rfind(':').map_or(0, |c| c + 1);
        let parts: Vec<&str> = address[colon..].split('.').collect();
        if parts.len() != 4
            || parts
                .iter()
                .any(|p| !DOTTED.is_match(p) || p.parse::<u32>().unwrap_or(256) > 255)
        {
            return bad();
        }
        let n: Vec<u32> = parts.iter().map(|p| p.parse().unwrap_or(0)).collect();
        address = format!(
            "{}{:x}:{:x}",
            &address[..colon],
            n[0] * 256 + n[1],
            n[2] * 256 + n[3]
        );
    }
    let halves: Vec<&str> = address.split("::").collect();
    let split = |s: &str| -> Vec<String> {
        if s.is_empty() {
            Vec::new()
        } else {
            s.split(':').map(str::to_owned).collect()
        }
    };
    let head = split(halves[0]);
    let tail = halves.get(1).map(|t| split(t)).unwrap_or_default();
    if halves.len() > 2
        || head.iter().chain(&tail).any(|p| !PART.is_match(p))
        || if halves.len() == 1 {
            head.len() != 8
        } else {
            head.len() + tail.len() >= 8
        }
    {
        return bad();
    }
    let mut words = [0u32; 8];
    for (i, p) in head.iter().enumerate() {
        words[i] = u32::from_str_radix(p, 16).unwrap_or(0);
    }
    for (i, p) in tail.iter().enumerate() {
        words[8 - tail.len() + i] = u32::from_str_radix(p, 16).unwrap_or(0);
    }
    Ok(words)
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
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
        if w[..5].iter().all(|&x| x == 0) && w[5] == 0xffff {
            return Ok(is_private_ipv4([
                w[6] >> 8,
                w[6] & 255,
                w[7] >> 8,
                w[7] & 255,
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

pub(crate) fn validate_url(value: Option<&Value>, path: &str) -> Result<String> {
    let Some(value) = value.and_then(Value::as_str).filter(|v| !v.is_empty()) else {
        return invalid(format!("{path} must be a nonempty HTTP(S) URL"));
    };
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
        .is_some_and(|port| port.as_str().parse::<u64>().map_or(true, |p| p > 65535))
    {
        return invalid(format!("{path} must be a valid absolute HTTP(S) URL"));
    }
    if is_private_host(&parts[1], path)? {
        return invalid(format!(
            "{path} must not target localhost, a private network, or a local hostname"
        ));
    }
    Ok(value.to_owned())
}

fn title(value: Option<&Value>, path: &str) -> Result<String> {
    let Some(value) = value.and_then(Value::as_str) else {
        return invalid(format!("{path} must be a string"));
    };
    if js_len(value) > MAX_TITLE_LENGTH {
        return invalid(format!("{path} exceeds {MAX_TITLE_LENGTH} characters"));
    }
    Ok(value.to_owned())
}

/// The collection rebuilt from what it says, so no ids, icons, histories or other data reach a token or a decoded
/// collection (validateCollection).
fn validate(value: &Value) -> Result<SharedCollection> {
    let Some(root) = value.as_object() else {
        return invalid("collection must be an object");
    };
    if root.get("version").and_then(Value::as_f64) != Some(1.) {
        return invalid("unsupported version; expected version 1");
    }
    let kind = match root.get("kind").and_then(Value::as_str) {
        Some("folder") => CollectionKind::Folder,
        Some("split") => CollectionKind::Split,
        Some("selection") => CollectionKind::Selection,
        _ => return invalid("collection.kind must be folder, split, or selection"),
    };
    struct Count {
        items: usize,
        links: usize,
    }
    fn children(
        value: Option<&Value>,
        depth: usize,
        path: &str,
        count: &mut Count,
    ) -> Result<Vec<SharedItem>> {
        let Some(list) = value.and_then(Value::as_array) else {
            return invalid(format!("{path} must be an array"));
        };
        if count.items + list.len() > MAX_ITEMS {
            return invalid(format!("collection exceeds {MAX_ITEMS} items"));
        }
        let mut out = Vec::with_capacity(list.len());
        for (index, value) in list.iter().enumerate() {
            if depth > MAX_DEPTH {
                return invalid(format!("collection exceeds depth {MAX_DEPTH}"));
            }
            count.items += 1;
            if count.items > MAX_ITEMS {
                return invalid(format!("collection exceeds {MAX_ITEMS} items"));
            }
            let item_path = format!("{path}[{index}]");
            let Some(item) = value.as_object() else {
                return invalid(format!("{item_path} must be an object"));
            };
            let item_title = title(item.get("title"), &format!("{item_path}.title"))?;
            match item.get("kind").and_then(Value::as_str) {
                Some("link") => {
                    count.links += 1;
                    if count.links > MAX_LINKS {
                        return invalid(format!("collection exceeds {MAX_LINKS} links"));
                    }
                    out.push(SharedItem::Link {
                        title: item_title,
                        url: validate_url(item.get("url"), &format!("{item_path}.url"))?,
                    });
                }
                Some("folder") => out.push(SharedItem::Folder {
                    title: item_title,
                    children: children(
                        item.get("children"),
                        depth + 1,
                        &format!("{item_path}.children"),
                        count,
                    )?,
                }),
                _ => return invalid(format!("{item_path}.kind must be link or folder")),
            }
        }
        Ok(out)
    }
    let title = title(root.get("title"), "collection.title")?;
    let mut count = Count { items: 0, links: 0 };
    Ok(SharedCollection {
        version: 1,
        kind,
        title,
        children: children(root.get("children"), 1, "collection.children", &mut count)?,
    })
}

/// The collection as a share token (encodeSharedCollection).
pub fn encode(collection: &SharedCollection) -> Result<String> {
    let value = serde_json::to_value(collection).map_err(|e| Invalid(e.to_string()))?;
    let raw = serde_json::to_string(&validate(&value)?).map_err(|e| Invalid(e.to_string()))?;
    let units: Vec<u16> = raw.encode_utf16().collect();
    if units.len() > MAX_RAW_LENGTH {
        return invalid(format!(
            "serialized data exceeds {MAX_RAW_LENGTH} characters"
        ));
    }
    let token = compress(&units);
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
    let raw = decompress(token)
        .filter(|units| !units.is_empty())
        .and_then(|units| String::from_utf16(&units).ok());
    let Some(raw) = raw.filter(|raw| compress(&raw.encode_utf16().collect::<Vec<_>>()) == token)
    else {
        return invalid("compressed share token is malformed or noncanonical");
    };
    let value: Value = serde_json::from_str(&raw)
        .map_err(|_| Invalid("decompressed data is not valid JSON".into()))?;
    validate(&value)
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
    fn count(items: &[SharedItem]) -> usize {
        items
            .iter()
            .map(|item| match item {
                SharedItem::Link { .. } => 1,
                SharedItem::Folder { children, .. } => count(children),
            })
            .sum()
    }
    let value = serde_json::to_value(collection).map_err(|e| Invalid(e.to_string()))?;
    Ok(count(&validate(&value)?.children))
}
