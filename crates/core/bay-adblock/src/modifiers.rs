//! uBO's modifier options adblock-rust 0.13 doesn't know: its parser drops a whole rule for one unrecognised option.
//! This module lifts those rules out of the list before the engine sees them, and applies them itself:
//!
//! - `$urlskip=` follows a redirect tracker's own URL out of the request, as uBO's `urlskip.js` does (trusted
//!   `ublock-*` lists only). The result may be another origin, which the engine follows as the list intends.
//! - `$uritransform=/re/replacement/` rewrites a matching URL before it loads.
//! - `$removeparam` removes query parameters: a name, `~name`, `|prefix`, `/regex/`, or every parameter with no
//!   value. Its exceptions keep the parameters they name (or all of them when they name none).
//! - `$header=name[:value]` blocks a response whose headers match (wildcards and `/re/flags` values).
//! - `$ipaddress=` blocks a response from an address (literal, `*` wildcards or a regex).
//! - `$permissions=` adds a `Permissions-Policy` to a document's response.
//! - `$strict1p`/`$strict3p` ask that the request's hostname equal (or differ from) the document's hostname, which is
//!   stricter than adblock-rust's registrable-domain `$1p`.
//! - `$replace=/re/replacement/flags` replaces text in a response body before the renderer parses it.
//! - HTML filtering (`##^selector`) removes elements from an HTML response (`crate::html`), as uBO does.
//! - `$requestheader=name[:value]` blocks a request whose headers match, as `$header` does a response's.
//! - `$cname` exceptions lift a block found through a hostname's CNAME for the sites they name.
//! - `##^responseheader(name)` removes a header from a response for the matching site, and generic cosmetic
//!   exceptions (`#@#selector`) un-hide a selector on every site.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use adblock::Engine;
use adblock::filters::network::{
    FilterPart, NetworkFilter, NetworkFilterFeaturesMask, NetworkFilterMask,
    NetworkFilterMaskHelper,
};
use adblock::lists::{FilterSet, ParseOptions, ParsedLine, parse_filter};
use adblock::request::{Request, RequestMethod};
use aho_corasick::AhoCorasick;
use base64::Engine as _;
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

use crate::adapt::{is_not_network_rule, split_rule};
use crate::body;
use crate::html::{self, HtmlRules, HtmlSpec};
use crate::removeparam::is_type_option;

/// A rule's line as given, and whether its list may use trusted options (`$urlskip`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    #[serde(default)]
    pub rules: Vec<RuleSpec>,
    #[serde(default)]
    pub response_headers: Vec<ResponseHeaderSpec>,
    #[serde(default)]
    pub cosmetic_exceptions: Vec<String>,
    /// `##^selector` HTML filters, in list order (uBO's HTML filtering engine).
    #[serde(default)]
    pub html_rules: Vec<HtmlSpec>,
    /// Plain `@@` exceptions, for `$header`/`$ipaddress` rules: uBO's header check treats one as
    /// an allow for the whole response. Kept in the main list too. Compiled into the binary
    /// `exceptions` engine on build and omitted from the serialized JSON cache.
    #[serde(skip)]
    pub exceptions: Vec<String>,
}

impl Spec {
    pub(crate) fn merge(&mut self, other: Spec) {
        self.rules.extend(other.rules);
        self.response_headers.extend(other.response_headers);
        self.cosmetic_exceptions.extend(other.cosmetic_exceptions);
        self.html_rules.extend(other.html_rules);
        self.exceptions.extend(other.exceptions);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleSpec {
    pub line: String,
    pub trusted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseHeaderSpec {
    pub domains: Vec<String>,
    pub names: Vec<String>,
    pub exception: bool,
}

/// A rule's actions, with the pattern and the options the engine still understands.
struct Rule {
    matcher: RuleMatcher,
    exception: bool,
    types: Types,
    prefilter: Prefilter,
    source_domains: SourceDomainScope,
    strict_party: Option<bool>,
    urlskip: Option<UrlSkip>,
    /// A `$uritransform` rule; `transform` is its directive, none on an exception (which names one by `value_key`).
    transforms: bool,
    transform: Option<Transform>,
    removeparam: Option<Prune>,
    /// The option's value on a rule that changes a request or a response: uBO matches exceptions to blocks by it.
    value_key: String,
    header: Option<HeaderCheck>,
    ip: Option<IpCheck>,
    permissions: Option<String>,
    /// A `$replace` rule; `replace` is its directive, none on an exception (which names one by `value_key`).
    replaces: bool,
    /// `$replace=` in a response body, for text responses this request matches.
    replace: Option<TextReplace>,
    /// `$requestheader=`: the request is blocked when its headers match.
    request_header: Option<HeaderCheck>,
    /// A `$urlskip` exception, which names the skip it cancels by `value_key`, or all with none.
    urlskip_exception: bool,
    /// A `$cname` exception: blocks found through a CNAME don't apply to the documents it matches.
    cname: bool,
    /// `$important`: exceptions don't cancel it.
    important: bool,
    /// `$redirect=` on a rule with a response condition: the resource answering a response it blocks.
    stand_in: Option<String>,
    /// Blocks the request when it matches, unless a modifier redirects it first (`$urlskip`, a strict party rule).
    block: bool,
}

enum SimplePattern {
    /// `""`, `"*"`, or a protocol-only filter (`|https://`) whose constraints live in `mask`.
    Any,
    /// `||host^` or `||host/literal` with a plain ASCII hostname.
    Host {
        host: String,
        path_prefix: Option<String>,
    },
    /// Case-insensitive substring pattern without wildcards or anchors (e.g. `/ads/banner.js`).
    Plain(String),
    /// Case-insensitive left-anchored literal (`|pattern`).
    LeftAnchor(String),
    /// Case-insensitive right-anchored literal (`pattern|`).
    RightAnchor(String),
    /// Case-insensitive exact URL literal (`|pattern|`).
    Exact(String),
    /// Complete regex (`/pattern/`, optional `$match-case`), matching `adblock-rust`'s
    /// `RegexManager` (`regex::bytes::RegexBuilder::new(...).unicode(false)`) without building a
    /// per-rule FlatBuffer `adblock::Engine`.
    CompleteRegex {
        pattern: String,
        compiled: OnceLock<Option<regex::bytes::Regex>>,
    },
}

impl SimplePattern {
    fn matches(&self, mask: NetworkFilterMask, request: &Request) -> bool {
        match self {
            Self::Any => true,
            Self::Host { host, path_prefix } => {
                let name = request
                    .hostname
                    .strip_suffix('.')
                    .unwrap_or(&request.hostname);
                if name != host
                    && !name
                        .strip_suffix(host.as_str())
                        .is_some_and(|prefix| prefix.ends_with('.'))
                {
                    return false;
                }
                if let Some(prefix) = path_prefix {
                    // Mirror adblock-rust's `check_pattern_hostname_left_anchor_filter`:
                    // find the first occurrence of `host` in the URL and compare the
                    // immediately following bytes case-insensitively (non-match-case).
                    let Some(pos) = request.url.find(host.as_str()) else {
                        return false;
                    };
                    let after = pos + host.len();
                    if !request
                        .url
                        .get(after..after + prefix.len())
                        .is_some_and(|slice| slice.eq_ignore_ascii_case(prefix))
                    {
                        return false;
                    }
                }
                true
            }
            Self::Plain(literal) => request_url_lower(request).contains(literal.as_str()),
            Self::LeftAnchor(literal) => request_url_lower(request).starts_with(literal.as_str()),
            Self::RightAnchor(literal) => request_url_lower(request).ends_with(literal.as_str()),
            Self::Exact(literal) => request_url_lower(request).as_ref() == literal.as_str(),
            Self::CompleteRegex { pattern, compiled } => {
                let Some(re) = compiled
                    .get_or_init(|| {
                        regex::bytes::RegexBuilder::new(pattern)
                            .unicode(false)
                            .build()
                            .ok()
                    })
                    .as_ref()
                else {
                    return false;
                };
                if mask.match_case() {
                    re.is_match(request.url.as_bytes())
                } else {
                    re.is_match(request_url_lower(request).as_bytes())
                }
            }
        }
    }
}

#[inline]
fn request_url_lower(request: &Request) -> Cow<'_, str> {
    if request.url.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(request.url.to_ascii_lowercase())
    } else {
        Cow::Borrowed(&request.url)
    }
}

#[inline]
fn method_allowed(mask: NetworkFilterMask, method: Option<&RequestMethod>) -> bool {
    if !mask.intersects(NetworkFilterMask::FROM_ANY_METHODS) {
        return true;
    }
    let Some(method) = method else {
        return false;
    };
    let method_mask = NetworkFilterMask::from(method);
    !method_mask.is_empty() && mask.contains(method_mask)
}

enum RuleMatcher {
    /// An unconstrained `*$all` rule matches every supported request.
    All,
    /// Common rule shapes (`""`, `"*"`, `||host^`, `||host/literal`, plain/anchored literals,
    /// and complete `/regex/` patterns with optional `1p`/`3p`, `method=`, `match-case`, and
    /// `domain=`/`from=`) matched directly without constructing a per-rule FlatBuffer
    /// `adblock::Engine`.
    Simple {
        pattern: SimplePattern,
        mask: NetworkFilterMask,
        included: Option<Vec<adblock::utils::Hash>>,
        excluded: Option<Vec<adblock::utils::Hash>>,
    },
    /// Compiled lazily on first prefilter hit so cold launch never builds per-rule FlatBuffer
    /// engines for rules whose domains are not visited.
    Engine {
        line: String,
        engine: OnceLock<Box<Engine>>,
    },
}

impl RuleMatcher {
    fn matches(&self, request: &Request) -> bool {
        match self {
            Self::All => request.is_supported,
            Self::Simple {
                pattern,
                mask,
                included,
                excluded,
            } => {
                if !request.is_supported
                    || !mask.check_cpt_allowed(&request.request_type)
                    || (request.is_third_party && !mask.third_party())
                    || (!request.is_third_party && !mask.first_party())
                    || (request.is_https && !mask.for_https())
                    || (request.is_http && !mask.for_http())
                    || !method_allowed(*mask, request.method.as_ref())
                {
                    return false;
                }
                // The engine precomputes the source's suffix hashes and sorts each domain list.
                let matches = |domains: &[adblock::utils::Hash]| {
                    request
                        .source_hostname_hashes
                        .as_ref()
                        .is_some_and(|hashes| {
                            hashes
                                .iter()
                                .any(|hash| domains.binary_search(hash).is_ok())
                        })
                };
                included.as_deref().is_none_or(matches)
                    && !excluded.as_deref().is_some_and(matches)
                    && pattern.matches(*mask, request)
            }
            Self::Engine { line, engine } => engine
                .get_or_init(|| Box::new(build_engine(line)))
                .check_network_request(request)
                .should_block(),
        }
    }
}

/// Immutable inputs for one loader hop. No engine or verdict is cached: a list
/// update or pause between callbacks still takes effect. The body worker can
/// take ownership after the network callbacks finish.
pub struct BayFilterRequest {
    pub(crate) url: String,
    pub(crate) source: String,
    pub(crate) kind: String,
    kind_bit: Types,
    pub(crate) method: String,
    lower: String,
    source_host: String,
    pub(crate) host: String,
    pub(crate) navigation_id: i64,
    pub(crate) period: u64,
    parsed: OnceLock<Option<Request>>,
}

impl BayFilterRequest {
    pub(crate) fn new(url: &str, source: &str, kind: &str, method: &str) -> Self {
        Self {
            url: url.into(),
            source: source.into(),
            kind: kind.into(),
            kind_bit: Types::from_kind(kind),
            method: method.into(),
            lower: url.to_ascii_lowercase(),
            source_host: host_of(source),
            host: host_of(url),
            navigation_id: 0,
            period: crate::metrics::period(),
            parsed: OnceLock::new(),
        }
    }

    pub(crate) fn parsed(&self) -> Option<&Request> {
        self.parsed
            .get_or_init(|| Request::new(&self.url, &self.source, &self.kind, &self.method).ok())
            .as_ref()
    }

    fn matches(&self, rule: &Rule) -> bool {
        rule.types.allows_bit(self.kind_bit)
            && rule.prefilter.matches(&self.lower)
            && matches_rule(rule, self.parsed(), &self.source_host, &self.host)
    }
}

pub struct Modifiers {
    rule_specs: Vec<RuleSpec>,
    response_header_specs: Vec<ResponseHeaderSpec>,
    cosmetic_exceptions: Vec<String>,
    rules: Vec<Rule>,
    /// Plain exceptions, as block rules: one matching means uBO's `matchHeaders` allows.
    exceptions: Engine,
    html: HtmlRules,
    response_headers: ResponseHeaderIndex,
    index: RuleIndex,
}

/// Host/entity index for `##^responseheader(...)` rules so `discards_response_cookies`
/// and `removed_headers` avoid scanning every response-header rule on every request.
struct ResponseHeaderIndex {
    hosts: HashMap<String, Vec<usize>>,
    entities: HashMap<String, Vec<usize>>,
    others: Vec<usize>,
    cookie_hosts: HashMap<String, Vec<usize>>,
    cookie_entities: HashMap<String, Vec<usize>>,
    cookie_others: Vec<usize>,
    has_cookie_rules: bool,
}

impl ResponseHeaderIndex {
    fn new(rules: &[ResponseHeaderSpec]) -> Self {
        let mut index = Self {
            hosts: HashMap::new(),
            entities: HashMap::new(),
            others: Vec::new(),
            cookie_hosts: HashMap::new(),
            cookie_entities: HashMap::new(),
            cookie_others: Vec::new(),
            has_cookie_rules: false,
        };
        for (at, rule) in rules.iter().enumerate() {
            let touches_cookie = rule.names.iter().any(|name| name == "set-cookie")
                || (rule.exception && rule.names.is_empty());
            if touches_cookie && !rule.exception {
                index.has_cookie_rules = true;
            }
            let mut indexed = false;
            for domain in rule.domains.iter().filter(|d| !d.starts_with('~')) {
                if let Some(entity) = domain
                    .strip_suffix(".*")
                    .filter(|e| !e.contains(['*', '?']))
                {
                    index
                        .entities
                        .entry(entity.to_owned())
                        .or_default()
                        .push(at);
                    if touches_cookie {
                        index
                            .cookie_entities
                            .entry(entity.to_owned())
                            .or_default()
                            .push(at);
                    }
                } else if domain.contains(['*', '?']) {
                    index.others.push(at);
                    if touches_cookie {
                        index.cookie_others.push(at);
                    }
                } else {
                    index.hosts.entry(domain.clone()).or_default().push(at);
                    if touches_cookie {
                        index
                            .cookie_hosts
                            .entry(domain.clone())
                            .or_default()
                            .push(at);
                    }
                }
                indexed = true;
            }
            if !indexed {
                index.others.push(at);
                if touches_cookie {
                    index.cookie_others.push(at);
                }
            }
        }
        index
    }

    fn candidates(
        hosts: &HashMap<String, Vec<usize>>,
        entities: &HashMap<String, Vec<usize>>,
        others: &[usize],
        host: &str,
    ) -> Vec<usize> {
        let mut found = Vec::new();
        for label in host_labels(host) {
            if let Some(list) = hosts.get(label) {
                found.extend_from_slice(list);
            }
        }
        if !entities.is_empty()
            && let Some(stem) = entity_stem(host)
        {
            for label in host_labels(stem) {
                if let Some(list) = entities.get(label) {
                    found.extend_from_slice(list);
                }
            }
        }
        found.extend_from_slice(others);
        if found.len() > 1 {
            found.sort_unstable();
            found.dedup();
        }
        found
    }
}

fn host_labels(host: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(host), |rest| {
        rest.split_once('.').map(|(_, rest)| rest)
    })
}

// Lock-free period-isolated prune peak counter:
// - bit 63: diagnostics enabled
// - bits 32..62: monotonic period epoch (late requests from an old epoch cannot pollute a new period)
// - bits 0..31: max candidate count seen in the current period
const PRUNE_ENABLED_BIT: u64 = 1 << 63;
const PRUNE_EPOCH_SHIFT: u32 = 32;
const PRUNE_PEAK_MASK: u64 = u32::MAX as u64;

struct PrunePeak(AtomicU64);

static PRUNE_STATE: PrunePeak = PrunePeak(AtomicU64::new(0));

/// Start a fresh diagnostics period, or discard the counter when sharing is off.
pub fn set_prune_diagnostics(enabled: bool) {
    PRUNE_STATE.set_enabled(enabled);
}

/// Largest number of candidate removeparam rules since the previous summary.
pub fn take_max_prune_candidates() -> Option<usize> {
    PRUNE_STATE.take()
}

impl PrunePeak {
    fn set_enabled(&self, enabled: bool) {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            let next_epoch =
                ((current & !PRUNE_ENABLED_BIT) >> PRUNE_EPOCH_SHIFT).wrapping_add(1) & 0x7fff_ffff;
            let next =
                (if enabled { PRUNE_ENABLED_BIT } else { 0 }) | (next_epoch << PRUNE_EPOCH_SHIFT);
            match self
                .0
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }

    #[inline]
    fn ticket(&self) -> Option<u64> {
        let state = self.0.load(Ordering::Relaxed);
        (state & PRUNE_ENABLED_BIT != 0).then_some(state & !PRUNE_PEAK_MASK)
    }

    #[inline]
    fn record(&self, ticket: u64, count: usize) {
        let count = (count as u64).min(PRUNE_PEAK_MASK);
        let mut current = self.0.load(Ordering::Relaxed);
        while (current & !PRUNE_PEAK_MASK) == ticket && (current & PRUNE_PEAK_MASK) < count {
            let next = ticket | count;
            match self
                .0
                .compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }

    fn take(&self) -> Option<usize> {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            if current & PRUNE_ENABLED_BIT == 0 {
                return None;
            }
            let peak = (current & PRUNE_PEAK_MASK) as usize;
            let next = current & !PRUNE_PEAK_MASK;
            match self
                .0
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => return Some(peak),
                Err(observed) => current = observed,
            }
        }
    }
}

#[derive(Default)]
enum SourceDomainScope {
    #[default]
    Any,
    Scoped {
        hosts: Vec<adblock::utils::Hash>,
        entities: Vec<adblock::utils::Hash>,
        /// True when every positive host contains `.` (or is an entity stem), so bucketing by
        /// source host is more selective than a generic path substring prefilter.
        specific: bool,
    },
}

fn parse_source_domains(kept: &[&str]) -> SourceDomainScope {
    let mut scope = SourceDomainScope::Any;
    for &option in kept {
        let Some(value) = option
            .strip_prefix("domain=")
            .or_else(|| option.strip_prefix("from="))
        else {
            continue;
        };
        let mut hosts = Vec::new();
        let mut entities = Vec::new();
        let mut specific = true;
        let mut saw_positive = false;
        let mut unindexable = false;
        for entry in value.split('|') {
            if entry.starts_with('~') {
                continue;
            }
            // adblock-rust filters out `/regex/` entries from pipe-delimited domains.
            if entry.starts_with('/') && entry.ends_with('/') {
                continue;
            }
            saw_positive = true;
            if entry.is_empty() {
                unindexable = true;
                break;
            }
            let lower = entry.to_ascii_lowercase();
            if let Some(entity) = lower
                .strip_suffix(".*")
                .filter(|entity| !entity.is_empty() && !entity.contains(['*', '?']))
            {
                entities.push(adblock::utils::fast_hash(entity));
            } else if lower.contains(['*', '?']) {
                unindexable = true;
                break;
            } else {
                specific &= lower.contains('.');
                hosts.push(adblock::utils::fast_hash(&lower));
            }
        }
        if unindexable {
            scope = SourceDomainScope::Any;
        } else if saw_positive {
            hosts.sort_unstable();
            hosts.dedup();
            entities.sort_unstable();
            entities.dedup();
            scope = SourceDomainScope::Scoped {
                hosts,
                entities,
                specific,
            };
        }
    }
    scope
}

enum LiteralMatcher {
    Automaton(AhoCorasick),
    /// An oversized custom list where `AhoCorasick::new` fails: fall back to checking all literal rules.
    Fallback,
}

/// Indexes modifier rules by exact query key (`$removeparam=name`), exact response IP
/// (`$ipaddress=1.2.3.4`), positive source host / entity (`domain=`/`from=`), and URL literals
/// (Aho-Corasick) so only genuinely unconstrained rules stay in `fallback`.
#[derive(Default)]
struct UrlIndex {
    names: HashMap<String, Vec<usize>>,
    names_types: Types,
    ips: HashMap<String, Vec<usize>>,
    ips_types: Types,
    literals: OnceLock<LiteralMatcher>,
    literal_rules: Vec<usize>,
    literal_types: Types,
    source_hosts: HashMap<adblock::utils::Hash, Vec<usize>>,
    source_hosts_types: Types,
    source_entities: HashMap<adblock::utils::Hash, Vec<usize>>,
    source_entities_types: Types,
    fallback: Vec<usize>,
    fallback_types: Types,
}

impl UrlIndex {
    fn new(rules: &[Rule], selected: Vec<usize>) -> Self {
        let mut index = Self::default();
        for at in selected {
            let rule = &rules[at];
            if let Some(Prune::Name { name, not: false }) = &rule.removeparam {
                index.names.entry(name.clone()).or_default().push(at);
                index.names_types.0 |= rule.types.0;
                continue;
            }
            if let Some(IpCheck::Literal(ip)) = &rule.ip {
                index.ips.entry(ip.clone()).or_default().push(at);
                index.ips_types.0 |= rule.types.0;
                continue;
            }
            match (&rule.prefilter, &rule.source_domains) {
                (
                    Prefilter::Always,
                    SourceDomainScope::Scoped {
                        hosts, entities, ..
                    },
                )
                | (
                    Prefilter::Contains(_),
                    SourceDomainScope::Scoped {
                        hosts,
                        entities,
                        specific: true,
                    },
                ) => {
                    if !hosts.is_empty() {
                        index.source_hosts_types.0 |= rule.types.0;
                        for &hash in hosts {
                            index.source_hosts.entry(hash).or_default().push(at);
                        }
                    }
                    if !entities.is_empty() {
                        index.source_entities_types.0 |= rule.types.0;
                        for &hash in entities {
                            index.source_entities.entry(hash).or_default().push(at);
                        }
                    }
                }
                (Prefilter::Host(_) | Prefilter::Contains(_), _) => {
                    index.literal_rules.push(at);
                    index.literal_types.0 |= rule.types.0;
                }
                (Prefilter::Always, SourceDomainScope::Any) => {
                    index.fallback.push(at);
                    index.fallback_types.0 |= rule.types.0;
                }
            }
        }
        index
    }

    fn is_empty(&self) -> bool {
        self.names.is_empty()
            && self.ips.is_empty()
            && self.literal_rules.is_empty()
            && self.source_hosts.is_empty()
            && self.source_entities.is_empty()
            && self.fallback.is_empty()
    }

    fn matcher(&self, rules: &[Rule]) -> &LiteralMatcher {
        self.literals.get_or_init(|| {
            let patterns = self
                .literal_rules
                .iter()
                .map(|&at| match &rules[at].prefilter {
                    Prefilter::Host(text) | Prefilter::Contains(text) => text.as_str(),
                    Prefilter::Always => "",
                });
            match AhoCorasick::new(patterns) {
                Ok(matcher) => LiteralMatcher::Automaton(matcher),
                // An oversized custom list must still apply in list order.
                Err(_) => LiteralMatcher::Fallback,
            }
        })
    }

    fn candidates_for(
        &self,
        rules: &[Rule],
        hop: &BayFilterRequest,
        prune_url: Option<&str>,
        ip: Option<&str>,
    ) -> Cow<'_, [usize]> {
        self.candidates(
            rules,
            &hop.lower,
            &hop.source_host,
            hop.kind_bit,
            || {
                hop.parsed()
                    .and_then(|request| request.source_hostname_hashes.as_deref())
            },
            prune_url,
            ip,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn candidates<'a, 'b>(
        &'a self,
        rules: &[Rule],
        lower: &str,
        source_host: &str,
        kind_bit: Types,
        source_hashes: impl FnOnce() -> Option<&'b [adblock::utils::Hash]>,
        prune_url: Option<&str>,
        ip: Option<&str>,
    ) -> Cow<'a, [usize]> {
        // Overlapping hosts, multi-label domains, and repeated keys can select the same rule
        // more than once. Keep zero-allocation fast paths when 0 or 1 bucket matches.
        let mut single: Option<&'a [usize]> = None;
        let mut hits: Vec<usize> = Vec::new();
        if self.literal_types.allows_bit(kind_bit) {
            match self.matcher(rules) {
                LiteralMatcher::Automaton(matcher) => {
                    for found in matcher.find_overlapping_iter(lower) {
                        hits.push(self.literal_rules[found.pattern().as_usize()]);
                    }
                }
                LiteralMatcher::Fallback => {
                    single = Some(&self.literal_rules);
                }
            }
        }
        let mut push_slice = |slice: &'a [usize]| {
            if slice.is_empty() {
                return;
            }
            if !hits.is_empty() {
                hits.extend_from_slice(slice);
            } else if let Some(prev) = single.take() {
                hits.reserve(prev.len() + slice.len());
                hits.extend_from_slice(prev);
                hits.extend_from_slice(slice);
            } else {
                single = Some(slice);
            }
        };
        if self.source_hosts_types.allows_bit(kind_bit) && !source_host.is_empty() {
            if source_host.is_ascii() {
                for label in host_labels(source_host) {
                    if let Some(indices) = self.source_hosts.get(&adblock::utils::fast_hash(label))
                    {
                        push_slice(indices);
                    }
                }
                if let Some(stripped) = source_host.strip_suffix('.') {
                    for label in host_labels(stripped) {
                        if let Some(indices) =
                            self.source_hosts.get(&adblock::utils::fast_hash(label))
                        {
                            push_slice(indices);
                        }
                    }
                }
            } else if let Some(hashes) = source_hashes() {
                for hash in hashes {
                    if let Some(indices) = self.source_hosts.get(hash) {
                        push_slice(indices);
                    }
                }
            }
        }
        if self.source_entities_types.allows_bit(kind_bit) && !source_host.is_empty() {
            let host = source_host.strip_suffix('.').unwrap_or(source_host);
            if let Some(stem) = entity_stem(host) {
                for label in host_labels(stem) {
                    if let Some(indices) =
                        self.source_entities.get(&adblock::utils::fast_hash(label))
                    {
                        push_slice(indices);
                    }
                }
            }
        }
        if let Some(ip) = ip
            && self.ips_types.allows_bit(kind_bit)
            && let Some(indices) = self.ips.get(ip)
        {
            push_slice(indices);
        }
        if let Some(url) = prune_url
            && self.names_types.allows_bit(kind_bit)
        {
            // Prune::apply only removes keys. If it removes the entire query, a
            // following fragment containing '?' can become the next prune's input.
            for query in url
                .split('#')
                .filter_map(|part| part.split_once('?').map(|(_, q)| q))
            {
                for part in query.split('&') {
                    let key = part.split_once('=').map_or(part, |(key, _)| key);
                    if let Some(indices) = self.names.get(key) {
                        push_slice(indices);
                    }
                }
            }
        }
        let fallback: &[usize] = if self.fallback_types.allows_bit(kind_bit) {
            &self.fallback
        } else {
            &[]
        };
        if hits.is_empty() {
            return match (single, fallback.is_empty()) {
                (None, _) => Cow::Borrowed(fallback),
                (Some(slice), true) => Cow::Borrowed(slice),
                (Some(slice), false) => {
                    let mut merged = Vec::with_capacity(slice.len() + fallback.len());
                    merged.extend_from_slice(slice);
                    merged.extend_from_slice(fallback);
                    merged.sort_unstable();
                    merged.dedup();
                    Cow::Owned(merged)
                }
            };
        }
        hits.extend_from_slice(fallback);
        if hits.len() > 1 {
            hits.sort_unstable();
            hits.dedup();
        }
        Cow::Owned(hits)
    }
}

/// Keep list order within each stage without scanning unrelated actions on every request and response.
struct RuleIndex {
    transforms: UrlIndex,
    removeparams: UrlIndex,
    urlskips: UrlIndex,
    urlskip_exceptions: UrlIndex,
    blocks: UrlIndex,
    responses: UrlIndex,
    replaces: UrlIndex,
    request_headers: UrlIndex,
    cnames: Vec<usize>,
    has_non_exception_replaces: bool,
}

impl RuleIndex {
    fn new(rules: &[Rule]) -> Self {
        let mut transforms = Vec::new();
        let mut removeparams = Vec::new();
        let mut urlskips = Vec::new();
        let mut urlskip_exceptions = Vec::new();
        let mut blocks = Vec::new();
        let mut responses = Vec::new();
        let mut replaces = Vec::new();
        let mut request_headers = Vec::new();
        let mut cnames = Vec::new();
        let mut has_non_exception_replaces = false;

        for (at, rule) in rules.iter().enumerate() {
            if rule.transforms {
                transforms.push(at);
            }
            if rule.removeparam.is_some() {
                removeparams.push(at);
            }
            if rule.urlskip.is_some() && !rule.exception {
                urlskips.push(at);
            }
            if rule.urlskip_exception {
                urlskip_exceptions.push(at);
            }
            if rule.block {
                blocks.push(at);
            }
            if rule.header.is_some() || rule.ip.is_some() || rule.permissions.is_some() {
                responses.push(at);
            }
            if rule.replaces {
                replaces.push(at);
                has_non_exception_replaces |= !rule.exception;
            }
            if rule.request_header.is_some() {
                request_headers.push(at);
            }
            if rule.cname {
                cnames.push(at);
            }
        }

        Self {
            transforms: UrlIndex::new(rules, transforms),
            removeparams: UrlIndex::new(rules, removeparams),
            urlskips: UrlIndex::new(rules, urlskips),
            urlskip_exceptions: UrlIndex::new(rules, urlskip_exceptions),
            blocks: UrlIndex::new(rules, blocks),
            responses: UrlIndex::new(rules, responses),
            replaces: UrlIndex::new(rules, replaces),
            request_headers: UrlIndex::new(rules, request_headers),
            cnames,
            has_non_exception_replaces,
        }
    }

    fn has_request_rules(&self) -> bool {
        !self.transforms.is_empty()
            || !self.removeparams.is_empty()
            || !self.urlskips.is_empty()
            || !self.blocks.is_empty()
    }
}

/// What a response gets, and whether it is blocked.
#[derive(Default, Serialize)]
pub struct ResponseMatch {
    pub blocked: bool,
    /// What answers a blocked response in its place (`$redirect=` on a condition's rule): the resource's name here, its
    /// data URL from [`crate::Blocker::response`].
    pub stand_in: Option<String>,
    /// Response headers to add, in order.
    pub headers: Vec<(String, String)>,
    /// Response headers to remove, lowercased.
    pub removed_headers: Vec<String>,
}

type Bits = u16;

#[derive(Clone, Copy, Default)]
struct Types(Bits);

impl Types {
    const DOCUMENT: Bits = 1 << 0;
    const SUBDOCUMENT: Bits = 1 << 1;
    const SCRIPT: Bits = 1 << 2;
    const IMAGE: Bits = 1 << 3;
    const STYLESHEET: Bits = 1 << 4;
    const OBJECT: Bits = 1 << 5;
    const XHR: Bits = 1 << 6;
    const PING: Bits = 1 << 7;
    const WEBSOCKET: Bits = 1 << 8;
    const MEDIA: Bits = 1 << 9;
    const FONT: Bits = 1 << 10;
    const OTHER: Bits = 1 << 11;
    const ALL: Bits = Self::DOCUMENT
        | Self::SUBDOCUMENT
        | Self::SCRIPT
        | Self::IMAGE
        | Self::STYLESHEET
        | Self::OBJECT
        | Self::XHR
        | Self::PING
        | Self::WEBSOCKET
        | Self::MEDIA
        | Self::FONT
        | Self::OTHER;

    fn from_kind(kind: &str) -> Self {
        Self(match kind {
            "document" | "doc" => Self::DOCUMENT,
            "subdocument" | "frame" => Self::SUBDOCUMENT,
            "script" => Self::SCRIPT,
            "image" => Self::IMAGE,
            "stylesheet" | "css" => Self::STYLESHEET,
            "object" => Self::OBJECT,
            "xmlhttprequest" | "xhr" => Self::XHR,
            "ping" | "beacon" => Self::PING,
            "websocket" => Self::WEBSOCKET,
            "media" => Self::MEDIA,
            "font" => Self::FONT,
            _ => Self::OTHER,
        })
    }

    #[inline]
    fn allows_bit(self, bit: Self) -> bool {
        self.0 & bit.0 != 0
    }
}

/// A cheap test before an engine lookup: most rules are anchored to a host that a URL either contains or not.
enum Prefilter {
    Always,
    Host(String),
    Contains(String),
}

impl Prefilter {
    fn matches(&self, url_lower: &str) -> bool {
        match self {
            Self::Always => true,
            Self::Host(host) | Self::Contains(host) => url_lower.contains(host),
        }
    }

    fn of(pattern: &str) -> Self {
        let pattern = pattern.trim();
        if let Some(host) = pattern.strip_prefix("||") {
            let host = host.split(['/', '^', '?', '|', '*']).next().unwrap_or("");
            if host.len() >= 3 && host.is_ascii() {
                return Self::Host(host.to_ascii_lowercase());
            }
            return Self::Always;
        }
        // Complete regexes (`/pattern/`) cannot use a naive leading-run literal because
        // quantifiers (`?`, `*`, `{0,n}`) or alternation (`|`) can make the opening run optional.
        if pattern.starts_with('/') && pattern.ends_with('/') && pattern.len() > 1 {
            return Self::Always;
        }
        // A literal opening run (as in `/ads/banner.js`) narrows a rule that isn't host-anchored.
        let mut literal = String::new();
        for c in pattern.chars() {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | '=') {
                literal.push(c.to_ascii_lowercase());
            } else {
                break;
            }
        }
        if literal.len() >= 6 {
            Self::Contains(literal)
        } else {
            Self::Always
        }
    }
}

/// uBO's body filterer only rewrites text: `text/*` plus the listed application and audio types. Event streams are
/// left alone: buffering a stream that never ends would break it.
fn filterable_mime(mime: &str) -> bool {
    if mime == "text/event-stream" {
        return false;
    }
    mime.starts_with("text/")
        || matches!(
            mime,
            "application/dash+xml"
                | "application/javascript"
                | "application/json"
                | "application/mpegurl"
                | "application/vnd.api+json"
                | "application/vnd.apple.mpegurl"
                | "application/vnd.apple.mpegurl.audio"
                | "application/x-javascript"
                | "application/x-mpegurl"
                | "application/xhtml+xml"
                | "application/xml"
                | "audio/mpegurl"
                | "audio/x-mpegurl"
        )
}

/// A `Content-Type`'s MIME type, lowercased, without its parameters. Without one, uBO goes by the request's type.
fn body_mime<'a>(content_type: &'a str, kind: &str) -> Cow<'a, str> {
    let mime = content_type.split(';').next().unwrap_or("").trim();
    if mime.is_empty() {
        return Cow::Borrowed(match kind {
            "script" => "text/javascript",
            "stylesheet" => "text/css",
            _ => "text/plain",
        });
    }
    if mime.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(mime.to_ascii_lowercase())
    } else {
        Cow::Borrowed(mime)
    }
}

fn is_html(mime: &str) -> bool {
    matches!(mime, "text/html" | "application/xhtml+xml")
}

/// The URL a `$urlskip=...` rule extracts, step by step as uBO's `js/urlskip.js`.
struct UrlSkip {
    steps: Vec<Step>,
    allow_blocked: bool,
}

enum Step {
    Param(String),
    ParamAt(usize),
    Hash,
    Regex(LazyPattern),
    Https,
    Base64,
    SafeBase64,
    UriComponent,
}

impl UrlSkip {
    fn parse(value: &str) -> Option<Self> {
        let mut steps = Vec::new();
        let mut allow_blocked = false;
        for step in value.split_whitespace() {
            match step {
                "#" => steps.push(Step::Hash),
                "+https" => steps.push(Step::Https),
                "-base64" => steps.push(Step::Base64),
                "-safebase64" => steps.push(Step::SafeBase64),
                "-uricomponent" => steps.push(Step::UriComponent),
                "-blocked" => allow_blocked = true,
                _ if step.starts_with('?') && step.len() > 1 => {
                    steps.push(Step::Param(step[1..].to_owned()))
                }
                _ if step.starts_with('&') => {
                    let index = step[1..].parse::<usize>().ok()?.checked_sub(1)?;
                    steps.push(Step::ParamAt(index));
                }
                _ if step.starts_with('/') => {
                    // uBO keeps everything between the first and last `/`, so a `/` inside the pattern needs no escape.
                    let pattern = step.strip_prefix('/')?.strip_suffix('/')?;
                    let re = compile_regex(pattern, "")?;
                    steps.push(Step::Regex(re));
                }
                _ => return None,
            }
        }
        (!steps.is_empty()).then_some(Self {
            steps,
            allow_blocked,
        })
    }

    fn apply(&self, url: &str) -> Option<String> {
        let mut out = url.to_owned();
        for step in &self.steps {
            out = match step {
                Step::Hash => out.split_once('#')?.1.to_owned(),
                Step::Param(name) => {
                    let (_, value) = query_params(&out)?
                        .into_iter()
                        .find(|(key, _)| key == name)?;
                    value.replace(' ', "%20")
                }
                Step::ParamAt(index) => query_params(&out)?.into_iter().nth(*index)?.0,
                Step::Regex(re) => re.capture(&out)?,
                Step::Https => {
                    let rest = out
                        .strip_prefix("https://")
                        .or_else(|| out.strip_prefix("http://"))
                        .unwrap_or(&out);
                    if has_other_scheme(rest) {
                        return None;
                    }
                    format!("https://{rest}")
                }
                Step::Base64 => decode_base64(&out, false)?,
                Step::SafeBase64 => decode_base64(&out, true)?,
                Step::UriComponent => percent_decode_str(&out).decode_utf8().ok()?.into_owned(),
            };
        }
        is_web_url(&out).then_some(out)
    }
}

struct Transform {
    re: LazyPattern,
    replacement: Template,
    global: bool,
}

impl Transform {
    /// `rule` is the rule's own pattern: `uritransform=//$1/` applies a regex rule's regex.
    fn parse(value: &str, rule: &str) -> Option<Self> {
        let (pattern, rest) = delimited(value, '/')?;
        // The replacement follows the pattern's closing slash, up to its own; a trailing `//`
        // is an empty replacement, and anything after the last slash are flags.
        let (replacement, flags) = if let Some(flags) = rest.strip_prefix('/') {
            ("", flags)
        } else {
            until(rest, '/')?
        };
        let pattern = if pattern.is_empty() {
            rule.strip_prefix('/')?.strip_suffix('/')?
        } else {
            pattern
        };
        Some(Self {
            re: compile_regex(pattern, flags)?,
            replacement: Template::parse(&replacements(replacement)),
            global: flags.contains('g'),
        })
    }

    fn apply(&self, url: &str) -> Option<String> {
        let rewritten = self.re.replace(url, &self.replacement, self.global)?;
        is_web_url(&rewritten).then_some(rewritten)
    }
}

/// A `$replace` value: a JS-style regex and its replacement. uBO applies one directive per matching rule, first match
/// only unless the regex has the `g` flag.
struct TextReplace {
    re: LazyPattern,
    replacement: Template,
    global: bool,
}

impl TextReplace {
    fn parse(value: &str) -> Option<Self> {
        let (pattern, rest) = delimited(value, '/')?;
        let (replacement, flags) = if let Some(flags) = rest.strip_prefix('/') {
            ("", flags)
        } else {
            until(rest, '/')?
        };
        if pattern.is_empty() {
            return None;
        }
        Some(Self {
            re: compile_regex(pattern, flags)?,
            replacement: Template::parse(&replacements(replacement)),
            global: flags.contains('g'),
        })
    }

    fn apply(&self, text: &str) -> Option<String> {
        self.re.replace(text, &self.replacement, self.global)
    }
}

/// One `$removeparam` value: every parameter, a name, a prefix, or a regex.
enum Prune {
    All,
    Name { name: String, not: bool },
    Regex { re: LazyPattern, not: bool },
}

impl Prune {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Some(Self::All);
        }
        let (not, value) = match value.strip_prefix('~') {
            Some(value) => (true, value),
            None => (false, value),
        };
        if let Some((pattern, flags)) = delimited(value, '/') {
            return Some(Self::Regex {
                re: compile_regex(pattern, flags)?,
                not,
            });
        }
        // A leading `|` is an old spelling of an anchored regex.
        if let Some(pattern) = value.strip_prefix('|') {
            return Some(Self::Regex {
                re: compile_regex(&format!("^{pattern}"), "i")?,
                not,
            });
        }
        // uBO does not support several values in one `$removeparam`.
        if value.contains('|') || value.is_empty() {
            return None;
        }
        Some(Self::Name {
            name: value.to_owned(),
            not,
        })
    }

    /// Whether a parameter is one this value would remove (or, for an exception, keep).
    fn matches(&self, key: &str, raw_value: &str) -> bool {
        match self {
            Self::All => true,
            Self::Name { name, not } => (key == name) != *not,
            // uBO tests the regex against `name=decodedValue` (percent-decoded, but `+` kept).
            Self::Regex { re, not } => {
                let value = percent_decode_str(raw_value).decode_utf8_lossy();
                re.try_is_match(&format!("{key}={value}"))
                    .is_some_and(|matched| matched != *not)
            }
        }
    }
}

struct HeaderCheck {
    name: String,
    value: ValueCheck,
    not: bool,
}

enum ValueCheck {
    Empty,
    Literal(String),
    Regex(LazyPattern),
}

impl HeaderCheck {
    fn parse(value: &str) -> Option<Self> {
        let (name, rest) = value.split_once(':').unwrap_or((value, ""));
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        let (not, rest) = match rest.strip_prefix('~') {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let rest = rest.trim();
        if rest.is_empty() {
            return Some(Self {
                name,
                value: ValueCheck::Empty,
                not,
            });
        }
        if let Some((pattern, flags)) = delimited(rest, '/') {
            return Some(Self {
                name,
                value: ValueCheck::Regex(compile_regex(pattern, flags)?),
                not,
            });
        }
        let value = if rest.contains(['*', '?']) {
            ValueCheck::Regex(compile_glob(rest))
        } else {
            ValueCheck::Literal(rest.to_ascii_lowercase())
        };
        Some(Self { name, value, not })
    }

    fn matches(&self, headers: &[(String, String)]) -> bool {
        // uBO looks up the first header of that name, and a plain value is a substring test (it
        // becomes an unanchored, case-insensitive regex).
        let value = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&self.name))
            .map(|(_, value)| value.as_str());
        let Some(value) = value else {
            if self.not
                && let ValueCheck::Regex(re) = &self.value
                && !re.is_valid()
            {
                return false;
            }
            return self.not;
        };
        let matched = match &self.value {
            ValueCheck::Empty => return true,
            ValueCheck::Literal(literal) => value.to_ascii_lowercase().contains(literal),
            ValueCheck::Regex(re) => match re.try_is_match(value) {
                Some(matched) => matched,
                None => return false,
            },
        };
        matched != self.not
    }
}

enum IpCheck {
    Literal(String),
    Prefix(String),
    Lan,
    Loopback,
    Regex(LazyPattern),
}

impl IpCheck {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if let Some((pattern, flags)) = delimited(value, '/') {
            return Some(Self::Regex(compile_regex(pattern, flags)?));
        }
        match value {
            "" => None,
            "lan" => Some(Self::Lan),
            "loopback" => Some(Self::Loopback),
            // A trailing `*` is a prefix test; uBO doesn't give `?` a meaning here.
            _ if value.ends_with('*') => Some(Self::Prefix(value.trim_end_matches('*').to_owned())),
            _ if value.contains(['*', '?']) => None,
            _ => Some(Self::Literal(value.to_owned())),
        }
    }

    fn matches(&self, ip: &str) -> bool {
        match self {
            Self::Literal(literal) => ip == literal,
            Self::Prefix(prefix) => ip.starts_with(prefix),
            Self::Lan => is_lan(ip),
            Self::Loopback => ip == "127.0.0.1" || ip == "::1",
            Self::Regex(re) => re.is_match(ip),
        }
    }
}

/// uBO's `$ipaddress=lan`: the reserved addresses a local network uses.
fn is_lan(ip: &str) -> bool {
    match ip.parse() {
        Ok(std::net::IpAddr::V4(v4)) => is_lan_v4(v4),
        Ok(std::net::IpAddr::V6(v6)) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || v6.to_ipv4_mapped().is_some_and(is_lan_v4)
        }
        Err(_) => false,
    }
}

fn is_lan_v4(ip: std::net::Ipv4Addr) -> bool {
    ip.octets()[0] == 0 || ip.is_private() || ip.is_loopback() || ip.is_link_local()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    UrlSkip,
    UriTransform,
    RemoveParam,
    Header,
    RequestHeader,
    IpAddress,
    Permissions,
    StrictParty,
    Replace,
    Cname,
}

impl Action {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "urlskip" => Self::UrlSkip,
            "uritransform" => Self::UriTransform,
            "removeparam" => Self::RemoveParam,
            "header" | "responseheader" => Self::Header,
            "requestheader" => Self::RequestHeader,
            "ipaddress" => Self::IpAddress,
            "permissions" => Self::Permissions,
            "strict1p" | "strict-first-party" | "strict3p" | "strict-third-party" => {
                Self::StrictParty
            }
            "replace" => Self::Replace,
            "cname" => Self::Cname,
            _ => return None,
        })
    }
}

/// What [`extract`] took out of a list.
pub struct Extracted {
    /// The list without the rules this module handles.
    pub list: String,
    pub spec: Spec,
}

/// Lifts this module's rules out of a list, before the engine parses it. `trusted` is the list's scriptlet
/// permission: uBO only lets its own lists use `$urlskip`.
pub fn extract(list: &str, trusted: bool) -> Extracted {
    let mut extracted = Extracted {
        list: String::with_capacity(list.len()),
        spec: Spec::default(),
    };
    for line in list.lines() {
        let line = line.trim_end();
        if is_not_network_rule(line) {
            if let Some(selector) = line.strip_prefix("#@#") {
                // A generic exception (no host): adblock-rust rejects it, but it lifts a generic selector everywhere.
                if !selector.is_empty() && !selector.starts_with('^') {
                    extracted.spec.cosmetic_exceptions.push(selector.to_owned());
                    continue;
                }
            }
            if let Some(rule) = response_header_rule(line) {
                extracted.spec.response_headers.push(rule);
                continue;
            }
            if let Some(rule) = HtmlSpec::parse(line) {
                extracted.spec.html_rules.push(rule);
                continue;
            }
            extracted.list.push_str(line);
            extracted.list.push('\n');
            continue;
        }
        match modifier_actions(line) {
            Some(_) => {
                extracted.spec.rules.push(RuleSpec {
                    line: line.to_owned(),
                    trusted,
                });
                continue;
            }
            None => {
                if line.starts_with("@@") && is_plain_exception(line) {
                    extracted.spec.exceptions.push(line.to_owned());
                }
            }
        }
        extracted.list.push_str(line);
        extracted.list.push('\n');
    }
    extracted
}

/// Whether an exception is a general allow rule, the realm uBO's `matchHeaders` checks. An exception whose option
/// names another action (`$csp`, `$redirect`, `$generichide`…) only allows that action, not a response header block.
fn is_plain_exception(line: &str) -> bool {
    let Some(body) = line.strip_prefix("@@") else {
        return false;
    };
    let Some((_, options)) = split_rule(body) else {
        return true;
    };
    !options.iter().any(|option| {
        let name = option
            .trim_start_matches('~')
            .split('=')
            .next()
            .unwrap_or("")
            .trim();
        matches!(
            name,
            "csp"
                | "redirect"
                | "redirect-rule"
                | "generichide"
                | "ghide"
                | "elemhide"
                | "ehide"
                | "specifichide"
                | "shide"
                | "genericblock"
                | "badfilter"
        )
    })
}

/// The modifier options a network rule carries, if any.
fn modifier_actions(line: &str) -> Option<Vec<Action>> {
    let body = line.strip_prefix("@@").unwrap_or(line);
    let (_, options) = split_rule(body)?;
    let mut actions = Vec::new();
    for option in options {
        let name = option
            .trim_start_matches('~')
            .split('=')
            .next()
            .unwrap_or("")
            .trim();
        if let Some(action) = Action::of(name) {
            actions.push(action);
        }
    }
    (!actions.is_empty()).then_some(actions)
}

struct HtmlSpecList<'a>(&'a HtmlRules);

impl Serialize for HtmlSpecList<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.specs())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SerializedSpec<'a> {
    rules: &'a [RuleSpec],
    response_headers: &'a [ResponseHeaderSpec],
    cosmetic_exceptions: &'a [String],
    html_rules: HtmlSpecList<'a>,
}

impl Modifiers {
    pub fn new(spec: Spec) -> Self {
        let exceptions = build_exceptions(&spec.exceptions);
        Self::with_exceptions(spec, exceptions)
    }

    pub(crate) fn with_exceptions(spec: Spec, exceptions: Engine) -> Self {
        let Spec {
            rules: rule_specs,
            response_headers: response_header_specs,
            cosmetic_exceptions,
            html_rules,
            exceptions: _,
        } = spec;
        let rules: Vec<Rule> = rule_specs.iter().filter_map(parse_rule).collect();
        let index = RuleIndex::new(&rules);
        let html = HtmlRules::new(html_rules);
        let response_headers = ResponseHeaderIndex::new(&response_header_specs);
        Self {
            rule_specs,
            response_header_specs,
            cosmetic_exceptions,
            rules,
            exceptions,
            html,
            response_headers,
            index,
        }
    }

    pub(crate) fn serialize_exceptions(&self) -> Vec<u8> {
        self.exceptions.serialize()
    }

    pub(crate) fn serialize_spec(&self) -> Vec<u8> {
        serde_json::to_vec(&SerializedSpec {
            rules: &self.rule_specs,
            response_headers: &self.response_header_specs,
            cosmetic_exceptions: &self.cosmetic_exceptions,
            html_rules: HtmlSpecList(&self.html),
        })
        .unwrap_or_default()
    }

    fn rules_at<'a>(&'a self, index: &[usize]) -> impl Iterator<Item = &'a Rule> {
        index.iter().map(|&at| &self.rules[at])
    }

    /// Whether [`Modifiers::response`] can change a response at all.
    pub fn has_response_rules(&self) -> bool {
        !self.response_header_specs.is_empty() || !self.index.responses.is_empty()
    }

    /// Match just the host rule before the request starts. No request parsing, header
    /// lists or network-rule matching on the common (uncovered) path.
    pub fn discards_response_cookies(&self, host: &str) -> bool {
        if !self.response_headers.has_cookie_rules {
            return false;
        }
        let candidates = ResponseHeaderIndex::candidates(
            &self.response_headers.cookie_hosts,
            &self.response_headers.cookie_entities,
            &self.response_headers.cookie_others,
            host,
        );
        let mut discard = false;
        for at in candidates {
            let rule = &self.response_header_specs[at];
            if domain_list_matches(&rule.domains, host) {
                if rule.exception {
                    return false;
                }
                discard = true;
            }
        }
        discard
    }

    /// The resources `$redirect=` names on rules with a response condition.
    pub fn stand_ins(&self) -> impl Iterator<Item = &str> {
        self.rules
            .iter()
            .filter_map(|rule| rule.stand_in.as_deref())
    }

    /// Whether any `$requestheader` rule exists.
    pub fn has_request_header_rules(&self) -> bool {
        !self.index.request_headers.is_empty()
    }

    /// Whether a response body can be rewritten at all (`$replace`, HTML `##^`).
    pub fn has_body_rules(&self) -> bool {
        !self.html.is_empty() || self.index.has_non_exception_replaces
    }

    /// Whether [`Modifiers::filter_body`] should see this response: uBO's body-filter gates plus a matching
    /// `$replace` or HTML rule. `status` is 0 when there is no response, and a partial response isn't a whole body.
    pub fn body_filter_applies(
        &self,
        hop: &BayFilterRequest,
        status: i32,
        content_type: &str,
        content_disposition: &str,
    ) -> bool {
        let kind = hop.kind.as_str();
        if matches!(status, 0 | 206)
            || hop.host.is_empty()
            || !matches!(hop.method.as_str(), "GET" | "POST")
            || matches!(kind, "font" | "image" | "media" | "websocket")
            || !content_disposition.is_empty()
                && !content_disposition
                    .get(..6)
                    .is_some_and(|start| start.eq_ignore_ascii_case("inline"))
        {
            return false;
        }
        let mime = body_mime(content_type, kind);
        if !filterable_mime(&mime) {
            return false;
        }
        !self.replaces_for(hop).is_empty() || (is_html(&mime) && self.html.applies(&hop.host))
    }

    /// The response body after `$replace` and HTML `##^` filtering, or `None` when neither changed it.
    pub fn filter_body(
        &self,
        hop: &BayFilterRequest,
        content_type: &str,
        body: &[u8],
    ) -> Option<Vec<u8>> {
        let mime = body_mime(content_type, &hop.kind);
        if !filterable_mime(&mime) || body.len() > body::MAX_BODY {
            return None;
        }
        let encoding = body::charset(content_type, &mime, body)?;
        let (decoded, _, malformed) = encoding.decode(body);
        // Bytes the charset can't represent don't survive a round trip through a legacy charset.
        if malformed && encoding != encoding_rs::UTF_8 {
            return None;
        }
        let ticket = crate::metrics::period();
        let mut text = decoded.into_owned();
        let mut changed = false;
        for replace in self.replaces_for(hop) {
            if let Some(replaced) = replace.apply(&text) {
                text = replaced;
                changed = true;
            }
        }
        if is_html(&mime) {
            let html_rules = self.html.for_host(&hop.host);
            if html_rules.iter().any(|rule| !rule.spec.exception) {
                let mut document = scraper::Html::parse_document(&text);
                if html::filter(&mut document, &html_rules) {
                    text = document.html();
                    changed = true;
                }
            }
        }
        if changed && hop.kind == "script" {
            crate::metrics::script_rewritten(ticket);
        }
        changed.then(|| body::encode(&text, encoding))
    }

    /// The `$replace` directives this request matches, in list order, less what exceptions cancel.
    fn replaces_for<'a>(&'a self, hop: &BayFilterRequest) -> Vec<&'a TextReplace> {
        if !self.index.has_non_exception_replaces {
            return Vec::new();
        }
        let candidates = self
            .index
            .replaces
            .candidates_for(&self.rules, hop, None, None);
        if candidates.is_empty() {
            return Vec::new();
        }
        let matched: Vec<&Rule> = candidates
            .iter()
            .map(|&at| &self.rules[at])
            .filter(|rule| hop.matches(rule))
            .collect();
        if matched.is_empty() {
            return Vec::new();
        }
        drop_excepted(matched)
            .into_iter()
            .filter_map(|rule| rule.replace.as_ref())
            .filter(|replace| replace.re.is_valid())
            .collect()
    }

    /// The headers (lowercased) `$requestheader` rules would look at for this request; none for most requests.
    pub fn request_header_names(&self, hop: &BayFilterRequest) -> Vec<String> {
        let mut names: Vec<String> = self
            .request_header_rules_for(hop)
            .into_iter()
            .filter_map(|rule| Some(rule.request_header.as_ref()?.name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Whether `$requestheader` blocks a request with these headers. An exception with the same condition or a plain
    /// one matching the request cancels the block, as for `$header`.
    pub fn request_headers_blocked(
        &self,
        hop: &BayFilterRequest,
        headers: &[(String, String)],
    ) -> bool {
        let mut blocked = false;
        for rule in self.request_header_rules_for(hop) {
            if !rule
                .request_header
                .as_ref()
                .is_some_and(|check| check.matches(headers))
            {
                continue;
            }
            if rule.exception {
                return false;
            }
            blocked = true;
        }
        blocked
            && !hop.parsed().is_some_and(|request| {
                self.exceptions
                    .check_network_request(request)
                    .should_block()
            })
    }

    fn request_header_rules_for<'a>(&'a self, hop: &BayFilterRequest) -> Vec<&'a Rule> {
        if self.index.request_headers.is_empty() {
            return Vec::new();
        }
        let candidates = self
            .index
            .request_headers
            .candidates_for(&self.rules, hop, None, None);
        if candidates.is_empty() {
            return Vec::new();
        }
        candidates
            .iter()
            .map(|&at| &self.rules[at])
            .filter(|rule| hop.matches(rule))
            .collect()
    }

    /// Whether a `$cname` exception covers this document (uBO's `shouldExceptCname`).
    pub fn cname_excepted(&self, document: &str) -> bool {
        if self.index.cnames.is_empty() {
            return false;
        }
        let lower = document.to_ascii_lowercase();
        let host = host_of(document);
        let request = Request::new(document, document, "document", "GET").ok();
        self.rules_at(&self.index.cnames).any(|rule| {
            rule.cname
                && rule.prefilter.matches(&lower)
                && matches_rule(rule, request.as_ref(), &host, &host)
        })
    }

    pub fn cosmetic_exceptions(&self) -> &[String] {
        &self.cosmetic_exceptions
    }

    /// Applies URL transformations and request-time rules the main engine no longer sees. `blocked` is the engine's
    /// decision; `rewrite` is its `$removeparam` URL (usually none, since those rules live here). The returned bool is
    /// whether the replacement may cross origins.
    pub fn request(
        &self,
        hop: &BayFilterRequest,
        mut blocked: bool,
        rewrite: Option<String>,
    ) -> (bool, Option<String>, bool) {
        let url = hop.url.as_str();
        // A query rewrite would invalidate the signature. Keep blocking and redirect
        // rules independent of parameter filtering.
        let rewrite = rewrite.filter(|_| !bay_url::has_signature(url));
        if !self.index.has_request_rules() {
            return (blocked, rewrite, false);
        }
        let kind = hop.kind.as_str();

        // uBO applies a URI transform first, then the query prune, and only skips a URL when neither changed it.
        if !blocked {
            if !self.index.transforms.is_empty() {
                let candidates = self
                    .index
                    .transforms
                    .candidates_for(&self.rules, hop, None, None);
                if !candidates.is_empty() {
                    let transforms: Vec<&Rule> = self
                        .rules_at(&candidates)
                        .filter(|rule| hop.matches(rule))
                        .collect();
                    if !transforms.is_empty() {
                        for transform in drop_excepted(transforms)
                            .into_iter()
                            .filter_map(|rule| rule.transform.as_ref())
                        {
                            if let Some(rewritten) = transform.apply(url) {
                                let any_origin = !same_origin(url, &rewritten);
                                return (false, Some(rewritten), any_origin);
                            }
                        }
                    }
                }
            }
            // A URL with no query has nothing to prune. Avoid hundreds of global
            // $removeparam lookups for ordinary scripts, stylesheets and images.
            if (url.contains('?') || rewrite.is_some()) && !self.index.removeparams.is_empty() {
                let ticket = PRUNE_STATE.ticket();
                let candidates = self.index.removeparams.candidates_for(
                    &self.rules,
                    hop,
                    Some(rewrite.as_deref().unwrap_or(url)),
                    None,
                );
                if let Some(ticket) = ticket {
                    PRUNE_STATE.record(ticket, candidates.len());
                }
                let mut excepted: Vec<&str> = Vec::new();
                for rule in self.rules_at(&candidates) {
                    if rule.exception && hop.matches(rule) {
                        excepted.push(&rule.value_key);
                    }
                }
                // uBO cancels each block whose value an exception names, and an exception with no
                // value cancels them all. A blanket `$removeparam` still removes everything, even
                // when an exception names one parameter.
                if !excepted.contains(&"") {
                    let mut next = rewrite.clone();
                    for rule in self.rules_at(&candidates) {
                        if rule.exception {
                            continue;
                        }
                        let Some(prune) = &rule.removeparam else {
                            continue;
                        };
                        if !hop.matches(rule) {
                            continue;
                        }
                        if excepted.contains(&rule.value_key.as_str()) {
                            continue;
                        }
                        if let Some(rewritten) = prune.apply(next.as_deref().unwrap_or(url)) {
                            if next.is_none() && bay_url::has_signature(url) {
                                break;
                            }
                            next = Some(rewritten);
                        }
                    }
                    if next.is_some() {
                        let any_origin = next
                            .as_deref()
                            .is_some_and(|rewritten| !same_origin(url, rewritten));
                        return (false, next, any_origin);
                    }
                }
            }
        }

        // A `$urlskip` rule only redirects: a step that can't extract a URL leaves the request as
        // it is (uBO's urlSkip returns undefined, and the filter does nothing). uBO only skips the
        // resource types a navigation can be steered through, even if the rule names another.
        let skippable = matches!(
            kind,
            "document" | "subdocument" | "image" | "media" | "object" | "other"
        );
        let skips = if skippable && !self.index.urlskips.is_empty() {
            self.index
                .urlskips
                .candidates_for(&self.rules, hop, None, None)
        } else {
            Cow::default()
        };
        let mut skip_exceptions = None;
        for rule in self.rules_at(&skips) {
            if rule.exception {
                continue;
            }
            let Some(skip) = &rule.urlskip else {
                continue;
            };
            if blocked && !skip.allow_blocked {
                continue;
            }
            if !hop.matches(rule) {
                continue;
            }
            let excepted = !rule.important
                && self
                    .rules_at(skip_exceptions.get_or_insert_with(|| {
                        self.index
                            .urlskip_exceptions
                            .candidates_for(&self.rules, hop, None, None)
                    }))
                    .any(|exception| {
                        exception.urlskip_exception
                            && (exception.value_key.is_empty()
                                || exception.value_key == rule.value_key)
                            && hop.matches(exception)
                    });
            if excepted {
                continue;
            }
            if let Some(skipped_url) = skip.apply(url) {
                let any_origin = !same_origin(url, &skipped_url);
                return (false, Some(skipped_url), any_origin);
            }
        }

        // A rule whose only effect is its strict party constraint blocks like an ordinary block rule.
        if !self.index.blocks.is_empty() {
            let mut strict_blocked = false;
            let mut strict_excepted = false;
            for rule in self.rules_at(&self.index.blocks.candidates_for(
                &self.rules,
                hop,
                None,
                None,
            )) {
                if !hop.matches(rule) {
                    continue;
                }
                if rule.exception {
                    strict_excepted = true;
                } else {
                    strict_blocked = true;
                }
            }
            if strict_excepted {
                blocked = false;
            } else if strict_blocked {
                blocked = true;
            }
        }
        (blocked, rewrite, false)
    }

    pub(crate) fn removed_headers(&self, host: &str) -> Vec<String> {
        if self.response_header_specs.is_empty() {
            return Vec::new();
        }
        // ##^responseheader(name): a removable set, less the names (or the whole site) an exception keeps.
        let candidates = ResponseHeaderIndex::candidates(
            &self.response_headers.hosts,
            &self.response_headers.entities,
            &self.response_headers.others,
            host,
        );
        let mut removed: Vec<String> = Vec::new();
        let mut header_exceptions: Vec<String> = Vec::new();
        for at in candidates {
            let rule = &self.response_header_specs[at];
            if !domain_list_matches(&rule.domains, host) {
                continue;
            }
            if rule.exception {
                if rule.names.is_empty() {
                    return Vec::new();
                } else {
                    header_exceptions.extend(rule.names.iter().cloned());
                }
            } else {
                removed.extend(rule.names.iter().cloned());
            }
        }
        removed.retain(|name| !name.is_empty() && !header_exceptions.contains(name));
        removed.sort();
        removed.dedup();
        removed
    }

    /// Applies response rules: `$header=`, `$ipaddress=`, `$permissions=` and `##^responseheader(...)`.
    /// A plain exception matching the request cancels `$header`/`$ipaddress` blocks, as uBO's `matchHeaders` does;
    /// a `$permissions` exception cancels the value it names, or every one with none.
    pub fn response<'a>(
        &self,
        hop: &BayFilterRequest,
        ip: Option<&str>,
        headers: impl FnOnce() -> std::borrow::Cow<'a, [(String, String)]>,
    ) -> ResponseMatch {
        let mut matched = ResponseMatch {
            removed_headers: self.removed_headers(&hop.host),
            ..Default::default()
        };
        if self.index.responses.is_empty() {
            return matched;
        }
        // An IP or permissions rule (including generic ones) never needs headers.
        // Materialize them once, only after a $header rule matches this request.
        let headers = std::cell::LazyCell::new(headers);
        let mut permissions: Vec<&Rule> = Vec::new();
        let mut header_blocked = false;
        let mut header_excepted = false;
        let mut ip_blocked = false;
        let mut ip_excepted = false;
        let mut stand_in = None;
        for rule in self.rules_at(
            &self
                .index
                .responses
                .candidates_for(&self.rules, hop, None, ip),
        ) {
            if !rule.types.allows_bit(hop.kind_bit)
                || rule
                    .ip
                    .as_ref()
                    .is_some_and(|check| !ip.is_some_and(|ip| check.matches(ip)))
                || !hop.matches(rule)
                || rule
                    .header
                    .as_ref()
                    .is_some_and(|check| !check.matches(&headers))
            {
                continue;
            }
            if !rule.exception && rule.stand_in.is_some() {
                stand_in = rule.stand_in.clone();
            }
            if rule.header.is_some() {
                if rule.exception {
                    header_excepted = true;
                } else {
                    header_blocked = true;
                }
            }
            if rule.ip.is_some() {
                if rule.exception {
                    ip_excepted = true;
                } else {
                    ip_blocked = true;
                }
            }
            if rule.permissions.is_some() {
                permissions.push(rule);
            }
        }
        if (header_blocked && !header_excepted) || (ip_blocked && !ip_excepted) {
            // Plain exceptions only affect a response that would be blocked.
            // Most responses only need permissions or header edits, so don't
            // run them through the full exception engine preemptively.
            let excepted = hop.parsed().is_some_and(|request| {
                self.exceptions
                    .check_network_request(request)
                    .should_block()
            });
            if !excepted {
                matched.blocked = true;
                matched.stand_in = stand_in;
            }
        }
        let permissions: Vec<&str> = drop_excepted(permissions)
            .into_iter()
            .filter_map(|rule| rule.permissions.as_deref())
            .collect();
        if !permissions.is_empty() {
            matched
                .headers
                .push(("permissions-policy".to_owned(), permissions.join(", ")));
        }
        matched
    }
}

impl Prune {
    fn apply(&self, url: &str) -> Option<String> {
        let query_at = url.find('?')?;
        let fragment_at = url[query_at + 1..].find('#').map(|at| query_at + 1 + at);
        let end = fragment_at.unwrap_or(url.len());
        let query = &url[query_at + 1..end];
        if query.is_empty() {
            return None;
        }
        let mut kept: Vec<&str> = Vec::new();
        let mut removed = false;
        for part in query.split('&') {
            let (key, raw_value) = part.split_once('=').unwrap_or((part, ""));
            if self.matches(key, raw_value) {
                removed = true;
            } else if raw_value.is_empty() {
                kept.push(key);
            } else {
                kept.push(part);
            }
        }
        if !removed {
            return None;
        }
        let mut out = url[..query_at].to_owned();
        if !kept.is_empty() {
            out.push('?');
            out.push_str(&kept.join("&"));
        }
        if let Some(at) = fragment_at {
            out.push_str(&url[at..]);
        }
        Some(out)
    }
}

/// The matching rules that still apply, in list order: an exception with no value cancels them all, one with a value
/// the rules that have it, and neither an `$important` rule (uBO's `matchAndFetchModifiers`).
fn drop_excepted(matched: Vec<&Rule>) -> Vec<&Rule> {
    let (exceptions, mut rules): (Vec<&Rule>, Vec<&Rule>) =
        matched.into_iter().partition(|rule| rule.exception);
    if !exceptions.is_empty() {
        rules.retain(|rule| {
            rule.important
                || !exceptions
                    .iter()
                    .any(|other| other.value_key.is_empty() || other.value_key == rule.value_key)
        });
    }
    rules
}

fn matches_rule(
    rule: &Rule,
    request: Option<&Request>,
    source_host: &str,
    request_host: &str,
) -> bool {
    if let Some(strict_first_party) = rule.strict_party
        && (request_host == source_host) != strict_first_party
    {
        return false;
    }
    let Some(request) = request else {
        return false;
    };
    rule.matcher.matches(request)
}

fn parse_rule(spec: &RuleSpec) -> Option<Rule> {
    let line = spec.line.trim();
    let (exception, body) = match line.strip_prefix("@@") {
        Some(body) => (true, body),
        None => (false, line),
    };
    let (pattern, options) = split_rule(body)?;
    let mut kept: Vec<&str> = Vec::new();
    let mut types = Types(Types::ALL);
    let mut saw_type = false;
    let mut strict_party = None;
    let mut urlskip = None;
    let mut transforms = false;
    let mut transform = None;
    let mut removeparam = None;
    let mut value_key = String::new();
    let mut header = None;
    let mut ip = None;
    let mut permissions = None;
    let mut replaces = false;
    let mut replace = None;
    let mut request_header = None;
    let mut urlskip_exception = false;
    let mut cname = false;
    let mut important = false;
    let mut stand_in = None;
    let mut modifiers = 0;
    let mut conditions = 0;
    let mut other_action = false;
    let mut drop = false;
    for option in options {
        let negated = option.starts_with('~');
        let bare = option.trim_start_matches('~');
        let (name, value) = bare.split_once('=').unwrap_or((bare, ""));
        let name = name.trim();
        if let Some(action) = Action::of(name) {
            match action {
                Action::Cname => {
                    // uBO only gives `$cname` a meaning on an exception.
                    cname = exception;
                    drop |= !exception;
                }
                Action::RequestHeader => {
                    conditions += 1;
                    request_header = HeaderCheck::parse(value);
                }
                Action::UrlSkip => {
                    // uBO only lets trusted lists use $urlskip and $uritransform; elsewhere it rejects the rule.
                    if !spec.trusted {
                        return None;
                    }
                    modifiers += 1;
                    value_key = value.trim().to_owned();
                    urlskip_exception = exception;
                    if !exception {
                        urlskip = UrlSkip::parse(value);
                    }
                }
                Action::UriTransform => {
                    if !spec.trusted {
                        return None;
                    }
                    modifiers += 1;
                    transforms = true;
                    value_key = value.trim().to_owned();
                    if !exception {
                        transform = Some(Transform::parse(value, pattern)?);
                    }
                }
                Action::RemoveParam => {
                    modifiers += 1;
                    removeparam = Prune::parse(value);
                    value_key = value.trim().to_owned();
                }
                Action::Header => {
                    conditions += 1;
                    header = HeaderCheck::parse(value);
                }
                Action::IpAddress => {
                    conditions += 1;
                    ip = IpCheck::parse(value);
                }
                Action::Permissions => {
                    modifiers += 1;
                    value_key = value.trim().to_owned();
                    // Only an exception may leave the value out.
                    drop |= value_key.is_empty() && !exception;
                    permissions = Some(value.replace('|', ", "));
                }
                Action::Replace => {
                    modifiers += 1;
                    replaces = true;
                    value_key = value.trim().to_owned();
                    // An exception needs no directive of its own: it cancels by value, or all with none.
                    if !exception {
                        replace = Some(TextReplace::parse(value)?);
                    }
                }
                Action::StrictParty => {
                    strict_party = Some(name == "strict1p" || name == "strict-first-party")
                }
            }
            continue;
        }
        important |= name == "important";
        if name == "all" {
            saw_type = true;
            types.0 = Types::ALL;
            continue;
        }
        if is_type_option(name) {
            saw_type = true;
            let bit = Types::from_kind(name).0;
            if negated {
                types.0 &= !bit;
            } else {
                if types.0 == Types::ALL {
                    // The first positive type replaces the all-types default.
                    types.0 = 0;
                }
                types.0 |= bit;
            }
            kept.push(option);
            continue;
        }
        if matches!(name, "redirect" | "redirect-rule") && !value.is_empty() {
            // Only a response condition keeps it: the rule's own engine has no resources to redirect to.
            stand_in = Some((option, value.split(':').next().unwrap_or(value).to_owned()));
            continue;
        }
        if name == "csp" {
            other_action = true;
        }
        kept.push(option);
    }
    // uBO knows a request's address before it goes, so an address rule can redirect. A `$header` rule only cancels.
    if (ip.is_none() || header.is_some())
        && let Some((option, _)) = stand_in.take()
    {
        kept.push(option);
        other_action = true;
    }
    if drop
        || modifiers > 1
        || (modifiers > 0 && other_action)
        || (conditions > 0 && (modifiers > 0 || other_action))
        || (request_header.is_some() && conditions > 1)
    {
        // uBO keeps one action per rule, and a response condition can't be evaluated at request
        // time, so a rule that combines them never applies. Drop it rather than give it a
        // meaning uBO doesn't.
        return None;
    }
    // uBO's strict party compares hostnames, not registrable domains, so the engine's party test must not run first.
    if strict_party.is_some() {
        kept.retain(|option| {
            !matches!(
                option.trim_start_matches('~'),
                "1p" | "3p" | "first-party" | "third-party" | "strict1p" | "strict3p"
            )
        });
    }
    // `$permissions` implicitly applies only to documents.
    if !saw_type && permissions.is_some() && header.is_none() && ip.is_none() {
        types = Types(Types::DOCUMENT | Types::SUBDOCUMENT);
    }
    let has_action = urlskip.is_some()
        || transforms
        || removeparam.is_some()
        || header.is_some()
        || ip.is_some()
        || permissions.is_some()
        || replaces
        || request_header.is_some()
        || urlskip_exception
        || cname;
    let block = strict_party.is_some() && !has_action;
    if !block && !has_action {
        return None;
    }
    let matcher = if matches!(pattern, "" | "*") && kept.is_empty() && permissions.is_none() {
        RuleMatcher::All
    } else {
        let line = matcher_line(pattern, &kept, permissions.is_some());
        let filter = match parse_filter(&line, false, ParseOptions::default()) {
            Ok(ParsedLine::Network(filter))
                if filter.opt_to_domains.is_none()
                    && filter.opt_not_to_domains.is_none()
                    && !filter.features_mask.intersects(
                        NetworkFilterFeaturesMask::BAD_FILTER
                            | NetworkFilterFeaturesMask::IS_CSP
                            | NetworkFilterFeaturesMask::IS_REMOVEPARAM
                            | NetworkFilterFeaturesMask::GENERIC_HIDE,
                    ) =>
            {
                filter
            }
            _ => return None,
        };
        try_simple_matcher(filter, &kept).unwrap_or_else(|| RuleMatcher::Engine {
            line,
            engine: OnceLock::new(),
        })
    };
    let source_domains = parse_source_domains(&kept);
    Some(Rule {
        matcher,
        exception,
        types,
        prefilter: Prefilter::of(pattern),
        source_domains,
        strict_party,
        urlskip,
        transforms,
        transform,
        removeparam,
        value_key,
        header,
        ip,
        permissions,
        replaces,
        replace,
        request_header,
        urlskip_exception,
        cname,
        important,
        stand_in: stand_in.map(|(_, name)| name),
        block,
    })
}

/// Plain exceptions as block rules: one matching a request means uBO's header check would allow it. An exception
/// without a type option also matches documents, as it does for uBO's request filtering.
fn build_exceptions(lines: &[String]) -> Engine {
    let mut list = String::with_capacity(lines.len() * 32);
    for line in lines {
        let Some(body) = line.trim().strip_prefix("@@") else {
            continue;
        };
        let Some((pattern, options)) = split_rule(body) else {
            list.push_str(body);
            list.push_str("$all\n");
            continue;
        };
        list.push_str(pattern);
        list.push('$');
        list.push_str(&options.join(","));
        if !options.iter().any(|option| is_type_option(option)) {
            list.push_str(",all");
        }
        list.push('\n');
    }
    let mut set = FilterSet::new(false);
    set.add_filter_list(list, ParseOptions::default());
    Engine::new_with_filter_set(set)
}

fn is_plain_hostname(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

fn try_simple_matcher(filter: NetworkFilter<'_>, kept: &[&str]) -> Option<RuleMatcher> {
    if !filter.features_mask.is_empty()
        || kept
            .iter()
            .any(|option| option.trim_start_matches('~').starts_with("tag="))
    {
        return None;
    }
    let mask = filter.mask;
    let pattern = if !mask.is_hostname_anchor() && matches!(filter.filter, FilterPart::Empty) {
        // `adblock-rust` leaves `IS_REGEX` set after stripping `"*"` down to `FilterPart::Empty`,
        // where its pattern matcher unconditionally returns true.
        SimplePattern::Any
    } else if !mask.is_hostname_anchor() && !mask.is_regex() && !mask.is_complete_regex() {
        match filter.filter {
            FilterPart::Simple(text) if !mask.match_case() => {
                let text = text.into_owned();
                match (mask.is_left_anchor(), mask.is_right_anchor()) {
                    (true, true) => SimplePattern::Exact(text),
                    (true, false) => SimplePattern::LeftAnchor(text),
                    (false, true) => SimplePattern::RightAnchor(text),
                    (false, false) => SimplePattern::Plain(text),
                }
            }
            _ => return None,
        }
    } else if !mask.is_hostname_anchor() && mask.is_complete_regex() {
        match filter.filter {
            FilterPart::Simple(text)
                if text.len() >= 2 && text.starts_with('/') && text.ends_with('/') =>
            {
                let unescaped = text[1..text.len() - 1]
                    .replace("\\/", "/")
                    .replace("\\:", ":");
                SimplePattern::CompleteRegex {
                    pattern: unescaped,
                    compiled: OnceLock::new(),
                }
            }
            _ => return None,
        }
    } else if mask.is_hostname_anchor()
        && !mask.is_regex()
        && !mask.is_complete_regex()
        && !mask.match_case()
        && !mask.contains(NetworkFilterMask::IS_HOSTNAME_REGEX)
    {
        let host = filter.hostname.as_deref()?;
        if !is_plain_hostname(host) {
            return None;
        }
        match filter.filter {
            FilterPart::Empty if mask.is_right_anchor() && !mask.is_left_anchor() => {
                SimplePattern::Host {
                    host: host.to_owned(),
                    path_prefix: None,
                }
            }
            FilterPart::Simple(path)
                if mask.is_left_anchor()
                    && !mask.is_right_anchor()
                    && path.is_ascii()
                    && path.starts_with('/') =>
            {
                SimplePattern::Host {
                    host: host.to_owned(),
                    path_prefix: Some(path.into_owned()),
                }
            }
            _ => return None,
        }
    } else {
        return None;
    };
    Some(RuleMatcher::Simple {
        pattern,
        mask,
        included: filter.opt_domains,
        excluded: filter.opt_not_domains,
    })
}

fn matcher_line(pattern: &str, kept: &[&str], permissions: bool) -> String {
    let pattern = if pattern.is_empty() { "*" } else { pattern };
    let mut rule =
        String::with_capacity(pattern.len() + kept.iter().map(|s| s.len() + 1).sum::<usize>() + 10);
    rule.push_str(pattern);
    rule.push('$');
    let mut typed = false;
    for (i, option) in kept.iter().enumerate() {
        if i != 0 {
            rule.push(',');
        }
        rule.push_str(option);
        typed |= is_type_option(option);
    }
    if !typed {
        if !kept.is_empty() {
            rule.push(',');
        }
        rule.push_str(if permissions { "doc,frame" } else { "all" });
    }
    rule
}

fn build_engine(rule: &str) -> Engine {
    let mut set = FilterSet::new(false);
    set.add_filter_list(rule.to_owned(), ParseOptions::default());
    Engine::new_with_filter_set(set)
}

/// The text before the next unescaped delimiter, and what follows it.
fn until(text: &str, delimiter: char) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            c if c == delimiter => return Some((&text[..at], &text[at + 1..])),
            _ => {}
        }
    }
    None
}

/// The text between `open` and the next unescaped `close`, and what follows the closing delimiter.
fn delimited(text: &str, delimiter: char) -> Option<(&str, &str)> {
    until(text.strip_prefix(delimiter)?, delimiter)
}

/// A regex as the lists write it. uBO's escaping of `/` and `,` is for its own parser, not the regex. Patterns with
/// lookaround or backreferences, which Rust's `regex` rejects, fall back to `fancy-regex` (uBO lists use a few for
/// `$removeparam`), and then to a JavaScript regex engine for the rest of JS's syntax.
#[derive(Clone)]
pub(crate) enum Pattern {
    Fast(regex::Regex),
    Fancy(fancy_regex::Regex),
    Regress(regress::Regex),
}

impl Pattern {
    pub(crate) fn new(pattern: &str, flags: &str) -> Option<Self> {
        let pattern = pattern.replace("\\/", "/").replace("\\,", ",");
        let (icase, multiline, dot_all) = (
            flags.contains('i'),
            flags.contains('m'),
            flags.contains('s'),
        );
        if let Ok(re) = regex::RegexBuilder::new(&pattern)
            .case_insensitive(icase)
            .multi_line(multiline)
            .dot_matches_new_line(dot_all)
            .build()
        {
            return Some(Self::Fast(re));
        }
        let inline: String = [(icase, 'i'), (multiline, 'm'), (dot_all, 's')]
            .into_iter()
            .filter_map(|(on, flag)| on.then_some(flag))
            .collect();
        let inline = if inline.is_empty() {
            pattern.clone()
        } else {
            format!("(?{inline}){pattern}")
        };
        if let Ok(re) = fancy_regex::Regex::new(&inline) {
            return Some(Self::Fancy(re));
        }
        let regress_flags = regress::Flags {
            icase,
            multiline,
            dot_all,
            unicode: flags.contains('u'),
            unicode_sets: flags.contains('v'),
            ..Default::default()
        };
        regress::Regex::with_flags(&pattern, regress_flags)
            .ok()
            .map(Self::Regress)
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Fast(re) => re.is_match(text),
            Self::Fancy(re) => re.is_match(text).unwrap_or(false),
            Self::Regress(re) => re.find(text).is_some(),
        }
    }

    /// The first capture group of the first match (uBO's `$urlskip` and `$uritransform` use it).
    fn capture(&self, text: &str) -> Option<String> {
        match self {
            Self::Fast(re) => re
                .captures(text)?
                .get(1)
                .map(|capture| capture.as_str().to_owned()),
            Self::Fancy(re) => re
                .captures(text)
                .ok()
                .flatten()?
                .get(1)
                .map(|capture| capture.as_str().to_owned()),
            Self::Regress(re) => {
                let found = re.find(text)?;
                let range = found.group(1)?;
                text.get(range).map(str::to_owned)
            }
        }
    }

    /// The text with the first (or every, with `all`) match replaced; none for an unchanged text, or one a pattern
    /// gave up on (`fancy-regex` stops at its backtracking limit).
    fn replace(&self, text: &str, template: &Template, all: bool) -> Option<String> {
        let limit = usize::from(!all);
        let replaced = match self {
            Self::Fast(re) => re
                .replacen(text, limit, |found: &regex::Captures<'_>| {
                    let groups = found.len() - 1;
                    let whole = found.get_match().range();
                    template.expand(
                        text,
                        whole,
                        groups,
                        |at| Some(found.get(at)?.range()),
                        |name| Some(found.name(name)?.range()),
                    )
                })
                .into_owned(),
            Self::Fancy(re) => re
                .try_replacen(text, limit, |found: &fancy_regex::Captures<'_, str>| {
                    let groups = found.len() - 1;
                    let whole = found.get(0).map_or(0..0, |whole| whole.range());
                    template.expand(
                        text,
                        whole,
                        groups,
                        |at| Some(found.get(at)?.range()),
                        |name| Some(found.name(name)?.range()),
                    )
                })
                .ok()?
                .into_owned(),
            Self::Regress(re) => {
                let mut out = String::with_capacity(text.len());
                let mut last = 0;
                for found in re.find_iter(text).take(if all { usize::MAX } else { 1 }) {
                    out.push_str(&text[last..found.start()]);
                    out.push_str(&template.expand(
                        text,
                        found.range(),
                        found.captures.len(),
                        |at| found.group(at),
                        |name| found.named_group(name),
                    ));
                    last = found.end();
                }
                out.push_str(&text[last..]);
                out
            }
        };
        (replaced != text).then_some(replaced)
    }
}

/// A JavaScript replacement string, which every regex engine here expands the same way: uBO hands these to
/// `String.replace`, and Rust's own syntax reads `$1abc` as a group called `1abc`.
struct Template(Vec<Part>);

enum Part {
    Text(String),
    /// `$1` to `$99`: the digits as written, as JS only reads a second digit that names a group.
    Group(usize, Option<usize>),
    Named(String),
    Whole,
    Before,
    After,
}

impl Template {
    fn parse(replacement: &str) -> Self {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut rest = replacement;
        while let Some(at) = rest.find('$') {
            text.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let mut chars = after.chars();
            let first = chars.next();
            let second = chars.next();
            let (part, used) = match (first, second) {
                (Some('$'), _) => {
                    text.push('$');
                    (None, 1)
                }
                (Some('&'), _) => (Some(Part::Whole), 1),
                (Some('`'), _) => (Some(Part::Before), 1),
                (Some('\''), _) => (Some(Part::After), 1),
                (Some('<'), _) if after.contains('>') => {
                    let end = after.find('>').unwrap_or(0);
                    (Some(Part::Named(after[1..end].to_owned())), end + 1)
                }
                (Some(digit), next) if digit.is_ascii_digit() => {
                    let tens = digit as usize - '0' as usize;
                    let ones = next.and_then(|c| c.to_digit(10)).map(|one| one as usize);
                    (
                        Some(Part::Group(tens, ones)),
                        1 + usize::from(ones.is_some()),
                    )
                }
                _ => {
                    text.push('$');
                    (None, 0)
                }
            };
            if let Some(part) = part {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(part);
            }
            rest = &after[used..];
        }
        text.push_str(rest);
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Self(parts)
    }

    fn expand(
        &self,
        text: &str,
        whole: std::ops::Range<usize>,
        groups: usize,
        group: impl Fn(usize) -> Option<std::ops::Range<usize>>,
        named: impl Fn(&str) -> Option<std::ops::Range<usize>>,
    ) -> String {
        let slice = |range: Option<std::ops::Range<usize>>| {
            range.and_then(|range| text.get(range)).unwrap_or("")
        };
        let mut out = String::new();
        for part in &self.0 {
            match part {
                Part::Text(literal) => out.push_str(literal),
                Part::Whole => out.push_str(slice(Some(whole.clone()))),
                Part::Before => out.push_str(&text[..whole.start]),
                Part::After => out.push_str(&text[whole.end..]),
                Part::Named(name) => out.push_str(slice(named(name))),
                Part::Group(first, second) => {
                    let names_group = |at: &usize| (1..=groups).contains(at);
                    let two_digits = second.map(|second| first * 10 + second).filter(names_group);
                    if let Some(at) = two_digits {
                        out.push_str(slice(group(at)));
                        continue;
                    }
                    if names_group(first) {
                        out.push_str(slice(group(*first)));
                    } else {
                        // No such group: JS leaves the text as it was written.
                        out.push('$');
                        out.push_str(&first.to_string());
                    }
                    if let Some(second) = second {
                        out.push_str(&second.to_string());
                    }
                }
            }
        }
        out
    }
}

/// Lazily compiles a [`Pattern`] on first use so cold launch skips compiling regexes for
/// rules whose host or path prefilters never match during a session.
pub(crate) struct LazyPattern {
    pattern: String,
    flags: String,
    compiled: OnceLock<Option<Pattern>>,
}

impl LazyPattern {
    pub(crate) fn new(pattern: impl Into<String>, flags: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            flags: flags.into(),
            compiled: OnceLock::new(),
        }
    }

    fn get(&self) -> Option<&Pattern> {
        self.compiled
            .get_or_init(|| Pattern::new(&self.pattern, &self.flags))
            .as_ref()
    }

    fn is_valid(&self) -> bool {
        self.get().is_some()
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        self.get().is_some_and(|re| re.is_match(text))
    }

    fn try_is_match(&self, text: &str) -> Option<bool> {
        self.get().map(|re| re.is_match(text))
    }

    fn capture(&self, text: &str) -> Option<String> {
        self.get()?.capture(text)
    }

    fn replace(&self, text: &str, template: &Template, all: bool) -> Option<String> {
        self.get()?.replace(text, template, all)
    }
}

fn compile_regex(pattern: &str, flags: &str) -> Option<LazyPattern> {
    // Reject malformed suffixes instead of treating option text as regex flags.
    if !flags.bytes().all(|flag| b"dgimsuvy".contains(&flag)) {
        return None;
    }
    Some(LazyPattern::new(pattern, flags))
}

fn compile_glob(value: &str) -> LazyPattern {
    let mut pattern = String::with_capacity(value.len() * 2);
    for c in value.chars() {
        match c {
            '*' => pattern.push_str(".*"),
            '?' => pattern.push_str(".?"),
            c => pattern.push_str(&regex::escape(&c.to_string())),
        }
    }
    LazyPattern::new(pattern, "i")
}

fn replacements(value: &str) -> String {
    value
        .replace("\\/", "/")
        .replace("\\,", ",")
        .replace("\\$", "$")
}

fn query_params(url: &str) -> Option<Vec<(String, String)>> {
    let query_at = url.find('?')?;
    let end = url[query_at + 1..]
        .find('#')
        .map(|at| query_at + 1 + at)
        .unwrap_or(url.len());
    Some(
        url[query_at + 1..end]
            .split('&')
            .filter(|part| !part.is_empty())
            .map(|part| {
                let (key, value) = part.split_once('=').unwrap_or((part, ""));
                (form_decode(key), form_decode(value))
            })
            .collect(),
    )
}

fn form_decode(value: &str) -> String {
    let value = value.replace('+', " ");
    percent_decode_str(&value).decode_utf8_lossy().into_owned()
}

fn decode_base64(value: &str, safe: bool) -> Option<String> {
    let mut value: String = value
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '-' if safe => '+',
            '_' if safe => '/',
            c => c,
        })
        .collect();
    while !value.len().is_multiple_of(4) {
        value.push('=');
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value)
        .ok()?;
    String::from_utf8(bytes).ok()
}

fn has_other_scheme(value: &str) -> bool {
    let Some(colon) = value.find("://") else {
        return false;
    };
    colon > 0
        && value[..colon]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !value[..colon].eq_ignore_ascii_case("http")
        && !value[..colon].eq_ignore_ascii_case("https")
}

fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && !host_of(url).is_empty()
}

fn same_origin(a: &str, b: &str) -> bool {
    origin_of(a) == origin_of(b)
}

/// A URL's scheme, lowercased host and effective port: what makes two HTTP(S) URLs the same origin.
fn origin_of(url: &str) -> Option<(String, String, u16)> {
    let text = url.trim();
    let scheme_end = text.find("://")?;
    let scheme = text[..scheme_end].to_ascii_lowercase();
    let rest = &text[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut authority = &rest[..authority_end];
    // User information isn't part of the origin.
    if let Some(at) = authority.rfind('@') {
        authority = &authority[at + 1..];
    }
    let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let (host, after) = after_bracket.split_once(']')?;
        (
            host,
            after.strip_prefix(':').and_then(|port| port.parse().ok()),
        )
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        // A colon without a numeric port is part of an unbracketed IPv6 literal, which a URL
        // shouldn't have, but keep it as the host rather than splitting there.
        match port.parse::<u16>() {
            Ok(port) => (host, Some(port)),
            Err(_) => (authority, None),
        }
    } else {
        (authority, None)
    };
    let port = port.unwrap_or(match scheme.as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        _ => 0,
    });
    Some((scheme, host.to_ascii_lowercase(), port))
}

/// The lowercased host of a URL or origin ("" when it has none).
pub fn host_of(url: &str) -> String {
    let text = url.trim();
    let start = text.find("://").map(|at| at + 3).unwrap_or(0);
    let end = text[start..]
        .find(['/', '?', '#'])
        .map(|at| start + at)
        .unwrap_or(text.len());
    let mut authority = &text[start..end];
    if let Some(at) = authority.rfind('@') {
        authority = &authority[at + 1..];
    }
    if let Some(rest) = authority.strip_prefix('[') {
        authority = rest.split_once(']').map_or(rest, |(host, _)| host);
    } else if let Some((host, _)) = authority.split_once(':') {
        authority = host;
    }
    authority.to_ascii_lowercase()
}

fn response_header_rule(line: &str) -> Option<ResponseHeaderSpec> {
    let (exception, domains, name) = if let Some((domains, name)) = line.split_once("#@#^") {
        (true, domains, name)
    } else if let Some((domains, name)) = line.split_once("##^") {
        (false, domains, name)
    } else {
        return None;
    };
    let name = name.strip_prefix("responseheader(")?.strip_suffix(')')?;
    // uBO only lets these headers be removed: the ones a response can be steered by, without
    // touching the ones Chrome enforces itself.
    const REMOVABLE: [&str; 4] = ["location", "refresh", "report-to", "set-cookie"];
    let names: Vec<String> = name
        .split(',')
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| REMOVABLE.contains(&name.as_str()))
        .collect();
    if names.is_empty() {
        return None;
    }
    // A block rule with no site is meaningless; an exception without one lifts every site's removals.
    if !exception && domains.is_empty() {
        return None;
    }
    Some(ResponseHeaderSpec {
        domains: domains
            .split(',')
            .map(|domain| domain.trim().to_ascii_lowercase())
            .filter(|domain| !domain.is_empty())
            .collect(),
        names,
        exception,
    })
}

pub(crate) fn domain_list_matches(domains: &[String], host: &str) -> bool {
    let mut positive = false;
    let mut matched = false;
    for domain in domains {
        let (negated, domain) = match domain.strip_prefix('~') {
            Some(domain) => (true, domain),
            None => (false, domain.as_str()),
        };
        if domain_matches(domain, host) {
            if negated {
                return false;
            }
            matched = true;
        }
        positive |= !negated;
    }
    matched || !positive
}

fn domain_matches(domain: &str, host: &str) -> bool {
    if domain.is_empty() {
        return true;
    }
    if let Some(entity) = domain.strip_suffix(".*")
        && !entity.contains(['*', '?'])
    {
        return entity_stem(host).is_some_and(|stem| {
            stem == entity
                || stem
                    .strip_suffix(entity)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        });
    }
    if domain.contains(['*', '?']) {
        return glob_matches_ascii_ci(domain, host);
    }
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// Zero-allocation case-insensitive glob matcher (`*` matches 0+ chars, `?` matches 1 char).
fn glob_matches_ascii_ci(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// A hostname less its public suffix, which `example.*` in a list names: `www.example` for `www.example.co.uk`.
pub(crate) fn entity_stem(host: &str) -> Option<&str> {
    let suffix = psl::suffix_str(host)?;
    host.strip_suffix(suffix)?.strip_suffix('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Modifiers {
        fn test_response(
            &self,
            hop: &BayFilterRequest,
            ip: Option<&str>,
            headers: &[(String, String)],
        ) -> ResponseMatch {
            self.response(hop, ip, || std::borrow::Cow::Borrowed(headers))
        }
    }

    fn modifiers(lines: &str) -> Modifiers {
        Modifiers::new(extract(lines, true).spec)
    }

    fn request(blocker: &Modifiers, url: &str, kind: &str) -> (bool, Option<String>, bool) {
        blocker.request(
            &BayFilterRequest::new(url, "https://site.example/", kind, "GET"),
            false,
            None,
        )
    }

    #[test]
    fn unconstrained_matcher_preserves_engine_type_method_and_scheme_gates() {
        let engine = build_engine(&matcher_line("*", &[], false));
        for url in [
            "https://site.example/a?b=1",
            "http://site.example/",
            "ws://site.example/",
            "wss://site.example/",
            "ftp://site.example/",
            "file:///tmp/a",
        ] {
            for kind in [
                "document",
                "subdocument",
                "script",
                "stylesheet",
                "image",
                "xmlhttprequest",
                "ping",
                "font",
                "media",
                "websocket",
                "object",
                "other",
                "unknown",
            ] {
                for method in ["GET", "POST", "HEAD", "not-a-method"] {
                    if let Ok(request) = Request::new(url, "https://site.example/", kind, method) {
                        assert_eq!(
                            RuleMatcher::All.matches(&request),
                            engine.check_network_request(&request).should_block(),
                            "{url} {kind} {method}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn modifier_fast_path_preserves_engine_types_and_hostname_boundaries() {
        for (pattern, options) in [
            ("*", "~image"),
            ("*", "object-subrequest"),
            ("*", "~script,image"),
            ("||.site.example^", "all"),
            ("||site.example^", "all"),
            (
                "||site.example^",
                "domain=site.example|~ads.site.example,1p",
            ),
            ("||site.example^", "from=~site.example,3p,script"),
        ] {
            let rules = modifiers(&format!("{pattern}${options},removeparam=token"));
            let kept: Vec<_> = options.split(',').filter(|o| *o != "all").collect();
            let engine = build_engine(&matcher_line(pattern, &kept, false));
            for host in [
                "site.example",
                "www.site.example",
                "www.site.example.",
                "notsite.example",
            ] {
                let url = format!("https://{host}/?token=123");
                for source in [
                    "https://site.example/",
                    "https://ads.site.example/",
                    "https://other.test/",
                ] {
                    for kind in ["document", "subdocument", "image", "script", "other"] {
                        let hop = BayFilterRequest::new(&url, source, kind, "GET");
                        let expected = engine
                            .check_network_request(hop.parsed().unwrap())
                            .should_block();
                        assert_eq!(
                            rules.request(&hop, false, None).1.is_some(),
                            expected,
                            "{pattern}${options} {url} {source} {kind}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn wildcard_hosts_do_not_get_rejected_by_the_prefilter() {
        let rules = modifiers("||track.*.example^$removeparam=clickid\n");
        assert_eq!(
            request(
                &rules,
                "https://track.shop.example/?clickid=1&keep=2",
                "document"
            )
            .1,
            Some("https://track.shop.example/?keep=2".to_owned())
        );
        let rules = modifiers(
            "||track.shop.example^$removeparam=clickid\n\
             @@||track.*.example^$removeparam=clickid\n",
        );
        assert_eq!(
            request(
                &rules,
                "https://track.shop.example/?clickid=1&keep=2",
                "document"
            )
            .1,
            None
        );
        let rules = modifiers("||cdn.*.example^$script,header=server:nginx\n");
        assert!(
            rules
                .test_response(
                    &BayFilterRequest::new(
                        "https://cdn.shop.example/a.js",
                        "https://site.example/",
                        "script",
                        "GET"
                    ),
                    None,
                    &[("server".to_owned(), "nginx".to_owned())],
                )
                .blocked
        );
    }

    #[test]
    fn extracts_rules_the_engine_would_drop() {
        let extracted = extract(
            "||ads.example^\n\
             ||track.example/click$doc,urlskip=?url\n\
             ||remove.example/$doc,removeparam=/^utm_/\n\
             ||all.example/$removeparam\n\
             example.com##^responseheader(set-cookie)\n\
             #@#.ad\n",
            true,
        );
        assert_eq!(extracted.list, "||ads.example^\n");
        assert_eq!(extracted.spec.rules.len(), 3);
        assert_eq!(extracted.spec.response_headers.len(), 1);
        assert_eq!(extracted.spec.cosmetic_exceptions, [".ad"]);
    }

    #[test]
    fn follows_urlskip_steps() {
        let rules = modifiers(
            "||track.example/r$doc,urlskip=?url\n\
             ||encoded.example/r$doc,urlskip=/(aHR0c[^/]+)/ -base64\n\
             ||add.example/r$doc,urlskip=/\\/go\\/(example\\.com.*)/ +https\n",
        );
        assert_eq!(
            request(
                &rules,
                "https://track.example/r?url=https%3A%2F%2Fnews.example%2Fa%3Fb%3D1",
                "document"
            )
            .1,
            Some("https://news.example/a?b=1".to_owned())
        );
        assert_eq!(
            request(
                &rules,
                "https://encoded.example/r/aHR0cHM6Ly9uZXdzLmV4YW1wbGUvYQ",
                "document"
            )
            .1,
            Some("https://news.example/a".to_owned())
        );
        assert_eq!(
            request(&rules, "https://add.example/r/go/example.com/x", "document").1,
            Some("https://example.com/x".to_owned())
        );
    }

    #[test]
    fn urlskip_leaves_a_request_it_cannot_extract_and_is_trusted_only() {
        let rules = modifiers("||track.example^$doc,urlskip=?url\n");
        assert_eq!(
            request(&rules, "https://track.example/", "document"),
            (false, None, false)
        );
        // An untrusted list can't use $urlskip: uBO rejects the rule rather than blocking it.
        let spec = extract("||track.example^$doc,urlskip=?url\n", false).spec;
        let untrusted = Modifiers::new(spec);
        assert_eq!(
            untrusted.request(
                &BayFilterRequest::new(
                    "https://track.example/?url=https%3A%2F%2Fnews.example%2F",
                    "https://site.example/",
                    "document",
                    "GET"
                ),
                false,
                None
            ),
            (false, None, false)
        );
        let blocked = modifiers("||track.example^$doc,urlskip=?url -blocked\n");
        let (blocked, rewrite, any_origin) = blocked.request(
            &BayFilterRequest::new(
                "https://track.example/?url=https%3A%2F%2Fnews.example%2F",
                "https://track.example/",
                "document",
                "GET",
            ),
            true,
            None,
        );
        assert!(!blocked);
        assert_eq!(rewrite.as_deref(), Some("https://news.example/"));
        assert!(any_origin);
        // uBO only skips the resource types a page load can be steered through.
        let typed = modifiers("||track.example/r$urlskip=?url\n");
        assert_eq!(
            request(
                &typed,
                "https://track.example/r?url=https%3A%2F%2Fnews.example%2F",
                "script"
            ),
            (false, None, false)
        );
        assert_eq!(
            request(
                &typed,
                "https://track.example/r?url=https%3A%2F%2Fnews.example%2F",
                "image"
            )
            .1,
            Some("https://news.example/".to_owned())
        );
    }

    #[test]
    fn an_origin_includes_its_scheme_and_port() {
        assert!(same_origin(
            "https://example.com/a",
            "https://example.com:443/b"
        ));
        assert!(same_origin("http://example.com/", "http://example.com:80/"));
        assert!(!same_origin("http://example.com/", "https://example.com/"));
        assert!(!same_origin(
            "https://example.com:8443/",
            "https://example.com/"
        ));
        assert!(!same_origin("https://a.example/", "https://b.example/"));
    }

    #[test]
    fn transforms_a_uri_before_the_query_prune() {
        let rules = modifiers(
            "||shop.example/dp/*/ref=$doc,uritransform=/\\/ref=[^\\/?#]+//\n\
             ||replace.example/old$doc,uritransform=/old/new/g\n\
             ||prune.example^$doc,removeparam=/^utm_/\n\
             ||all.example^$doc,removeparam\n",
        );
        assert_eq!(
            request(&rules, "https://replace.example/old", "document").1,
            Some("https://replace.example/new".to_owned())
        );
        assert_eq!(
            request(&rules, "https://shop.example/dp/x/ref=abc?q=1", "document").1,
            Some("https://shop.example/dp/x?q=1".to_owned())
        );
        assert_eq!(
            request(
                &rules,
                "https://prune.example/?utm_source=x&keep=1",
                "document"
            )
            .1,
            Some("https://prune.example/?keep=1".to_owned())
        );
        assert_eq!(
            request(&rules, "https://all.example/?a=1&b=2", "document").1,
            Some("https://all.example/".to_owned())
        );
    }

    #[test]
    fn prune_diagnostics_discard_late_updates_from_a_previous_period() {
        let peak = PrunePeak(AtomicU64::new(0));
        peak.set_enabled(true);
        let old = peak.ticket().unwrap();
        peak.set_enabled(true);
        let current = peak.ticket().unwrap();
        peak.record(old, usize::MAX);
        assert_ne!(old, current);
        assert_eq!(peak.take(), Some(0));
        peak.record(current, 42);
        assert_eq!(peak.take(), Some(42));
        peak.set_enabled(false);
        assert!(peak.take().is_none());
    }

    #[test]
    fn unrelated_query_keys_and_hosts_do_not_visit_the_full_list() {
        use std::fmt::Write;
        let mut lines = String::new();
        for i in 0..100 {
            writeln!(lines, "$removeparam=key{i}").unwrap();
            writeln!(lines, "||skip{i}.example^$urlskip=?dest").unwrap();
            writeln!(lines, "||edit{i}.example^$uritransform=/old/new/").unwrap();
        }
        let rules = modifiers(&lines);
        let index = &rules.index;
        let url = "https://skip42.example/old?key99=1&key2=2&key2=3&Key1=4&other=key4";
        assert_eq!(
            &*index.removeparams.candidates(
                &rules.rules,
                url,
                "site.example",
                Types(Types::ALL),
                || None,
                Some(url),
                None,
            ),
            &[6, 297]
        );
        assert_eq!(
            &*index.urlskips.candidates(
                &rules.rules,
                url,
                "site.example",
                Types(Types::ALL),
                || None,
                None,
                None,
            ),
            &[127]
        );
        assert!(
            index
                .transforms
                .candidates(
                    &rules.rules,
                    url,
                    "site.example",
                    Types(Types::ALL),
                    || None,
                    None,
                    None,
                )
                .is_empty()
        );
    }

    #[test]
    fn prunes_use_raw_keys_from_the_engine_rewrite_and_match_the_original_url() {
        let rules = modifiers(concat!(
            "||site.example/original$removeparam=Case\n",
            "$removeparam=other\n",
            "@@||site.example^$removeparam=other\n",
            "$removeparam=/^utm_/\n",
        ));
        let rewritten = rules.request(
            &BayFilterRequest::new(
                "https://site.example/original",
                "https://site.example/",
                "document",
                "GET",
            ),
            false,
            Some("https://site.example/new?Case&case&%43ase&other&Case=2&utm_x=3#frag".into()),
        );
        assert_eq!(
            rewritten.1.as_deref(),
            Some("https://site.example/new?case&%43ase&other#frag")
        );
    }

    #[test]
    fn overlapping_literals_and_unanchored_rules_keep_list_order() {
        let rules = modifiers(concat!(
            "||shop.example/old$uritransform=/old/first/\n",
            "$uritransform=/old/second/\n",
            "||sub.shop.example/old$uritransform=/old/third/\n",
            "||shop.example/old$uritransform=/old/fourth/\n",
        ));
        let url = "https://sub.shop.example/old";
        assert_eq!(
            &*rules.index.transforms.candidates(
                &rules.rules,
                url,
                "site.example",
                Types(Types::ALL),
                || None,
                None,
                None,
            ),
            &[0, 1, 2, 3]
        );
        assert_eq!(
            request(&rules, url, "document").1.as_deref(),
            Some("https://sub.shop.example/first")
        );
    }

    #[test]
    fn important_urlskip_survives_a_blanket_exception() {
        let rules = modifiers(concat!(
            "||skip.example/out$doc,urlskip=?url,important\n",
            "@@||skip.example^$doc,urlskip\n",
        ));
        let url = "https://skip.example/out?url=https%3A%2F%2Fgo.example%2F";
        assert_eq!(
            request(&rules, url, "document").1.as_deref(),
            Some("https://go.example/")
        );
    }

    #[test]
    fn removeparam_names_regexes_and_exceptions() {
        let rules = modifiers(
            "$removeparam=/^utm_/\n\
             $removeparam=fbclid\n\
             @@||keep.example^$removeparam\n\
             @@||one.example^$removeparam=one\n",
        );
        assert_eq!(
            request(
                &rules,
                "https://site.example/?utm_source=x&fbclid=y&id=1",
                "document"
            )
            .1,
            Some("https://site.example/?id=1".to_owned())
        );
        let negated = modifiers("$removeparam=~keep\n");
        assert_eq!(
            request(&negated, "https://site.example/?keep=1&drop=2", "document").1,
            Some("https://site.example/?keep=1".to_owned())
        );
        assert!(
            request(
                &rules,
                "https://keep.example/?utm_source=x&fbclid=y",
                "document"
            )
            .1
            .is_none()
        );
        assert_eq!(
            request(
                &rules,
                "https://one.example/?utm_source=x&fbclid=y&one=1",
                "document"
            )
            .1,
            Some("https://one.example/?one=1".to_owned())
        );
        // A pattern Rust's regex can't compile (a negative lookahead) still applies through fancy-regex.
        let lookahead =
            modifiers("||video.example/media$doc,removeparam=/^((?!formats|profile).)*$/\n");
        assert_eq!(
            request(
                &lookahead,
                "https://video.example/media?formats=mp4&profile=1&tracking=2",
                "document"
            )
            .1,
            Some("https://video.example/media?formats=mp4&profile=1".to_owned())
        );
    }

    #[test]
    fn removeparam_exceptions_cancel_matching_values_only() {
        let rules = modifiers(
            "$removeparam=utm_source\n\
             $removeparam=fbclid\n\
             @@||site.example^$removeparam=fbclid\n",
        );
        // A named exception cancels the block with the same value, and only that one.
        assert_eq!(
            request(
                &rules,
                "https://site.example/?utm_source=x&fbclid=y&id=1",
                "document"
            )
            .1,
            Some("https://site.example/?fbclid=y&id=1".to_owned())
        );
        // uBO's except-all cancels every removeparam block on the site.
        let all = modifiers("$removeparam=utm_source\n@@||site.example^$removeparam\n");
        assert!(
            request(&all, "https://site.example/?utm_source=x", "document")
                .1
                .is_none()
        );
        // A blanket block still removes everything: a named exception can't carve one parameter out.
        let blanket = modifiers("$removeparam\n@@||site.example^$removeparam=keep\n");
        assert_eq!(
            request(&blanket, "https://site.example/?keep=1&drop=2", "document").1,
            Some("https://site.example/".to_owned())
        );
    }

    #[test]
    fn matches_response_headers_addresses_and_permissions() {
        let rules = modifiers(
            "||cdn.example/script.js$script,header=server:/^openresty\\//\n\
             ||bad.example^$doc,ipaddress=185.100.85.248\n\
             *$doc,permissions=compute-pressure=()|idle-detection=()\n\
             stream.example##^responseheader(set-cookie)\n",
        );
        let headers = vec![("Server".to_owned(), "openresty/1.2".to_owned())];
        let response = rules.test_response(
            &BayFilterRequest::new(
                "https://cdn.example/script.js",
                "https://site.example/",
                "script",
                "GET",
            ),
            None,
            &headers,
        );
        assert!(response.blocked);
        let response = rules.test_response(
            &BayFilterRequest::new(
                "https://cdn.example/script.js",
                "https://site.example/",
                "script",
                "GET",
            ),
            None,
            &[("Server".to_owned(), "nginx".to_owned())],
        );
        assert!(!response.blocked);
        let response = rules.test_response(
            &BayFilterRequest::new(
                "https://bad.example/",
                "https://bad.example/",
                "document",
                "GET",
            ),
            Some("185.100.85.248"),
            &[],
        );
        assert!(response.blocked);
        let response = rules.test_response(
            &BayFilterRequest::new(
                "https://ok.example/",
                "https://ok.example/",
                "document",
                "GET",
            ),
            Some("1.1.1.1"),
            &[],
        );
        assert!(!response.blocked);
        assert_eq!(
            response.headers,
            [(
                "permissions-policy".to_owned(),
                "compute-pressure=(), idle-detection=()".to_owned()
            )]
        );
        let response = rules.test_response(
            &BayFilterRequest::new(
                "https://stream.example/",
                "https://stream.example/",
                "document",
                "GET",
            ),
            None,
            &[],
        );
        assert_eq!(response.removed_headers, ["set-cookie"]);
    }

    #[test]
    fn a_plain_exception_lifts_header_blocks_but_not_permissions() {
        let rules = modifiers(
            "||cdn.example^$script,header=server:nginx\n@@||cdn.example^\n\
             *$doc,permissions=compute-pressure=()\n",
        );
        let headers = [("Server".to_owned(), "nginx".to_owned())];
        let allowed = rules.test_response(
            &BayFilterRequest::new(
                "https://cdn.example/a.js",
                "https://site.example/",
                "script",
                "GET",
            ),
            None,
            &headers,
        );
        assert!(!allowed.blocked);
        let page = rules.test_response(
            &BayFilterRequest::new(
                "https://page.example/",
                "https://page.example/",
                "document",
                "GET",
            ),
            None,
            &[],
        );
        assert_eq!(
            page.headers,
            [(
                "permissions-policy".to_owned(),
                "compute-pressure=()".to_owned()
            )]
        );
        // A `$csp` exception allows that directive only; it is not the general allow uBO's header match checks.
        let realm = modifiers(
            "||cdn.example^$script,header=server:nginx\n\
             @@||cdn.example^$csp=script-src 'none'\n",
        );
        assert!(
            realm
                .test_response(
                    &BayFilterRequest::new(
                        "https://cdn.example/a.js",
                        "https://site.example/",
                        "script",
                        "GET"
                    ),
                    None,
                    &headers,
                )
                .blocked
        );
    }

    #[test]
    fn matches_the_first_header_value_and_both_conditions() {
        let rules = modifiers(
            "||cdn.example/a.js$script,header=via:google\n\
             ||later.example/a.js$script,header=via:nginx\n\
             ||both.example/a.js$script,header=server:nginx,ipaddress=1.2.3.4\n\
             ||prefix.example/a.js$script,ipaddress=10.0.0.*\n",
        );
        let via: &[_] = &[
            ("Via".to_owned(), "cache, Google".to_owned()),
            ("Via".to_owned(), "nginx".to_owned()),
        ];
        let server: &[_] = &[("Server".to_owned(), "nginx".to_owned())];
        for (target, ip, headers, blocked) in [
            ("https://cdn.example/a.js", None, via, true),
            // uBO only reads the first header of that name, even when a later one would match.
            ("https://later.example/a.js", None, via, false),
            ("https://both.example/a.js", Some("5.6.7.8"), server, false),
            ("https://both.example/a.js", Some("1.2.3.4"), server, true),
            ("https://prefix.example/a.js", Some("10.0.0.7"), &[], true),
            ("https://prefix.example/a.js", Some("110.0.0.7"), &[], false),
        ] {
            let request = BayFilterRequest::new(target, "https://site.example/", "script", "GET");
            assert_eq!(
                rules.test_response(&request, ip, headers).blocked,
                blocked,
                "{target} {ip:?}"
            );
        }
    }

    #[test]
    fn drops_rules_whose_conditions_u_bo_cannot_evaluate() {
        fn assert_empty(spec: Spec) {
            assert!(spec.exceptions.is_empty());
            let modifiers = Modifiers::new(spec);
            assert!(modifiers.rules.is_empty());
            assert!(modifiers.response_header_specs.is_empty());
            assert!(modifiers.cosmetic_exceptions.is_empty());
        }
        // A response condition and a request-time modifier never meet in uBO, so it keeps neither.
        let spec = extract(
            "||mix.example^$doc,removeparam=x,header=server:nginx\n\
             ||redir.example^$script,redirect=noopjs,header=server:nginx\n",
            true,
        )
        .spec;
        assert_empty(spec);
        // An untrusted uritransform is rejected as a whole, not applied.
        let spec = extract("||shop.example/ref$doc,uritransform=/ref/x/\n", false).spec;
        assert_empty(spec);
    }

    #[test]
    fn strict_party_compares_hostnames_not_domains() {
        let strict1p = modifiers("||api.example/x$script,strict1p\n");
        assert_eq!(
            request(&strict1p, "https://api.example/x", "script"),
            (false, None, false)
        );
        let blocked = modifiers("||api.example/y$script,strict3p\n");
        assert_eq!(
            blocked.request(
                &BayFilterRequest::new(
                    "https://api.example/y",
                    "https://www.api.example/",
                    "script",
                    "GET"
                ),
                false,
                None
            ),
            (true, None, false)
        );
        let wildcard = modifiers("*$strict3p,ipaddress=0.0.0.0,domain=~0.0.0.0\n");
        assert_eq!(
            wildcard.request(
                &BayFilterRequest::new(
                    "https://site.example/",
                    "https://site.example/",
                    "document",
                    "GET"
                ),
                false,
                None
            ),
            (false, None, false)
        );
    }

    #[test]
    fn response_header_domains_cover_subdomains() {
        assert!(domain_matches("example.com", "www.example.com"));
        assert!(!domain_matches("example.com", "example.org"));
        assert!(!domain_list_matches(
            &["~a.example.com".to_owned()],
            "a.example.com"
        ));
        assert!(domain_list_matches(&[], "anything.example"));
    }

    #[test]
    fn malformed_flags_cannot_swallow_a_domain_restriction() {
        assert!(TextReplace::parse("/x/y/s,domain=site.example").is_none());
        assert!(Transform::parse("/x/y/g,domain=site.example", "*").is_none());
    }

    #[test]
    fn flagged_replacements_stay_on_their_listed_domains() {
        let rules = modifiers(
            r"$script,1p,replace=/^.{1,3}function.*window.document.{1,4}\s*$//s,domain=one.example|two.example",
        );
        let body = b"(function(){\ninit(window.document);})";
        for host in [
            "one.example",
            "two.example",
            "www.youtube.com",
            "mail.google.com",
        ] {
            let url = format!("https://{host}/app.js");
            let hop = BayFilterRequest::new(&url, &url, "script", "GET");
            let scoped = host.ends_with(".example");
            assert_eq!(
                rules.body_filter_applies(&hop, 200, "application/javascript", ""),
                scoped,
                "{host}"
            );
            assert_eq!(
                rules.filter_body(&hop, "application/javascript", body),
                scoped.then(Vec::new),
                "{host}"
            );
        }
    }

    #[test]
    fn replaces_text_in_a_response_body() {
        let rules = modifiers("||site.example^$replace=/openNewTab\\(\".*?\"\\)/null/g\n");
        assert!(rules.has_body_rules());
        assert!(rules.body_filter_applies(
            &BayFilterRequest::new(
                "https://site.example/app.js",
                "https://site.example/",
                "script",
                "GET"
            ),
            200,
            "application/javascript",
            "",
        ));
        assert!(!rules.body_filter_applies(
            &BayFilterRequest::new(
                "https://other.example/app.js",
                "https://other.example/",
                "script",
                "GET"
            ),
            200,
            "application/javascript",
            "",
        ));
        let body = b"openNewTab(\"a\");openNewTab(\"b\");";
        assert_eq!(
            rules
                .filter_body(
                    &BayFilterRequest::new(
                        "https://site.example/app.js",
                        "https://site.example/",
                        "script",
                        "GET"
                    ),
                    "application/javascript",
                    body,
                )
                .unwrap(),
            b"null;null;"
        );
    }

    #[test]
    fn html_filters_remove_elements_from_a_document() {
        let rules = modifiers(
            "site.example##^script:has-text(adserverDomain)\n\
             site.example##^script[data-cfasync]\n",
        );
        assert!(rules.has_body_rules());
        assert!(rules.body_filter_applies(
            &BayFilterRequest::new(
                "https://site.example/",
                "https://site.example/",
                "document",
                "GET"
            ),
            200,
            "text/html; charset=utf-8",
            "",
        ));
        assert!(!rules.body_filter_applies(
            &BayFilterRequest::new(
                "https://site.example/",
                "https://site.example/",
                "image",
                "GET"
            ),
            200,
            "text/html",
            "",
        ));
        let body = b"<html><head><script>var adserverDomain = 1;</script>\
                     <script data-cfasync>x()</script><script>keep()</script></head></html>";
        let filtered = rules
            .filter_body(
                &BayFilterRequest::new(
                    "https://site.example/",
                    "https://site.example/",
                    "document",
                    "GET",
                ),
                "text/html; charset=utf-8",
                body,
            )
            .unwrap();
        let text = String::from_utf8(filtered).unwrap();
        assert!(!text.contains("adserverDomain"));
        assert!(!text.contains("data-cfasync"));
        assert!(text.contains("keep()"));
    }

    #[test]
    fn body_filters_honour_methods_attachments_and_encodings() {
        let rules = modifiers("site.example##^script:has-text(ad)\n");
        let applies = |method: &str, status: i32, content_type: &str, disposition: &str| {
            rules.body_filter_applies(
                &BayFilterRequest::new(
                    "https://site.example/",
                    "https://site.example/",
                    "document",
                    method,
                ),
                status,
                content_type,
                disposition,
            )
        };
        assert!(applies("GET", 200, "text/html", ""));
        assert!(applies("POST", 200, "text/html; charset=utf-8", "inline"));
        assert!(!applies("PUT", 200, "text/html", ""));
        assert!(!applies("GET", 0, "text/html", ""));
        assert!(!applies("GET", 206, "text/html", ""));
        assert!(!applies("GET", 200, "text/html", "attachment; filename=x"));
        assert!(!applies("GET", 200, "image/png", ""));
        assert!(!applies("GET", 200, "text/event-stream", ""));
        assert!(
            rules
                .filter_body(
                    &BayFilterRequest::new(
                        "https://site.example/",
                        "https://site.example/",
                        "document",
                        "GET"
                    ),
                    "text/html; charset=made-up",
                    b"<script>ad</script>",
                )
                .is_none()
        );
    }

    #[test]
    fn expands_replacements_as_javascript_does() {
        let rules = modifiers(concat!(
            "||one.example^$replace=/(a)(b)/$2$1x$$$&/\n",
            "||two.example^$replace=/(?<=a)b/[$&]/g\n",
            "||three.example^$replace=/a.b/z/s\n",
            "||four.example^$replace=/(?<n>a)/$<n>$9$/\n",
        ));
        let filter = |host: &str, body: &str| {
            let url = format!("https://{host}/");
            rules
                .filter_body(
                    &BayFilterRequest::new(&url, &url, "xmlhttprequest", "GET"),
                    "text/plain",
                    body.as_bytes(),
                )
                .map(|out| String::from_utf8(out).unwrap())
        };
        assert_eq!(filter("one.example", "ab").as_deref(), Some("bax$ab"));
        assert_eq!(filter("two.example", "ab ab").as_deref(), Some("a[b] a[b]"));
        assert_eq!(filter("three.example", "a\nb").as_deref(), Some("z"));
        assert_eq!(filter("four.example", "a").as_deref(), Some("a$9$"));
        assert_eq!(filter("one.example", "nothing"), None);
    }

    #[test]
    fn exceptions_cancel_replace_directives() {
        let rules = modifiers(concat!(
            "||a.example^$replace=/x/y/\n",
            "||a.example^$important,replace=/k/l/\n",
            "@@||a.example^$replace\n",
            "||b.example^$replace=/x/y/\n",
            "||b.example^$replace=/p/q/\n",
            "@@||b.example^$replace=/x/y/\n",
        ));
        let filter = |url: &str, body: &[u8]| {
            rules
                .filter_body(
                    &BayFilterRequest::new(url, url, "xmlhttprequest", "GET"),
                    "text/plain",
                    body,
                )
                .map(|out| String::from_utf8(out).unwrap())
        };
        assert_eq!(filter("https://a.example/", b"xk").as_deref(), Some("xl"));
        assert_eq!(filter("https://b.example/", b"xp").as_deref(), Some("xq"));
    }

    #[test]
    fn request_header_rules_read_the_request() {
        let rules = modifiers(concat!(
            "||workers.dev/index.js$script,3p,requestheader=Cookie:*doubleclick.net*\n",
            "@@||allowed.workers.dev/index.js$script\n",
        ));
        let check = |url: &str, cookie: &str| {
            rules.request_headers_blocked(
                &BayFilterRequest::new(url, "https://site.example/", "script", "GET"),
                &[("Cookie".to_owned(), cookie.to_owned())],
            )
        };
        assert_eq!(
            rules.request_header_names(&BayFilterRequest::new(
                "https://a.workers.dev/index.js",
                "https://site.example/",
                "script",
                "GET"
            )),
            ["cookie"]
        );
        assert!(
            rules
                .request_header_names(&BayFilterRequest::new(
                    "https://a.workers.dev/other.js",
                    "https://site.example/",
                    "script",
                    "GET"
                ))
                .is_empty()
        );
        assert!(check("https://a.workers.dev/index.js", "x=doubleclick.net"));
        assert!(!check("https://a.workers.dev/index.js", "x=fine"));
        assert!(!check(
            "https://allowed.workers.dev/index.js",
            "x=doubleclick.net"
        ));
    }

    #[test]
    fn cname_exceptions_name_documents() {
        let rules = modifiers("@@||site.example^$cname\n||blocked.example^$cname\n");
        assert!(rules.cname_excepted("https://www.site.example/page"));
        assert!(!rules.cname_excepted("https://blocked.example/"));
        assert!(!rules.cname_excepted("https://other.example/"));
    }

    #[test]
    fn uritransform_with_no_pattern_uses_the_rule_regex() {
        let rules = modifiers(r"/(.*\/play\?.*)%2Cad(.*)/$uritransform=//$1$2/");
        assert_eq!(
            request(&rules, "https://site.example/play?a=1%2Cad&b=2", "script")
                .1
                .as_deref(),
            Some("https://site.example/play?a=1&b=2")
        );
    }

    #[test]
    fn uritransform_exceptions_cancel_the_rewrite() {
        // The first two as Bay's lists have them. Those have no exceptions, but a person's own rules may.
        let rules = modifiers(concat!(
            "||sulasokvids.net/watch.php?$doc,uritransform=/watch\\.php/video.php/\n",
            "||rottentomatoes.com/*/affiliates:$doc,uritransform=/\\/affiliates:[^\\/?#]+//\n",
            "@@||sulasokvids.net/watch.php?keep$uritransform\n",
            "@@||rottentomatoes.com/m/$uritransform=/\\/affiliates:[^\\/?#]+//\n",
            "@@||rottentomatoes.com/tv/$uritransform=/other/value/\n",
            "||must.example^$important,uritransform=/old/new/\n",
            "@@||must.example^$uritransform\n",
        ));
        let transform = |url: &str| request(&rules, url, "document").1;
        assert_eq!(
            transform("https://sulasokvids.net/watch.php?v=1").as_deref(),
            Some("https://sulasokvids.net/video.php?v=1")
        );
        assert_eq!(transform("https://sulasokvids.net/watch.php?keep"), None);
        assert_eq!(
            transform("https://www.rottentomatoes.com/m/dune/affiliates:x"),
            None
        );
        assert_eq!(
            transform("https://www.rottentomatoes.com/tv/dune/affiliates:x").as_deref(),
            Some("https://www.rottentomatoes.com/tv/dune")
        );
        assert_eq!(
            transform("https://must.example/old").as_deref(),
            Some("https://must.example/new")
        );
    }

    #[test]
    fn permissions_exceptions_cancel_what_they_name() {
        // The first three as Bay's lists have them.
        let rules = modifiers(concat!(
            "*$permissions=browsing-topics=(),from=~localhost|~127.0.0.1|~[::1]|~0.0.0.0|~[::]|~local\n",
            "*$permissions=idle-detection=(),from=~localhost|~127.0.0.1|~[::1]|~0.0.0.0|~[::]|~local\n",
            "@@||cjisonline.com^$permissions=browsing-topics=()\n",
            "@@||all.example^$permissions\n",
            "||empty.example^$permissions\n",
        ));
        let policy = |url: &str| {
            rules
                .test_response(
                    &BayFilterRequest::new(url, url, "document", "GET"),
                    None,
                    &[],
                )
                .headers
        };
        let header = |value: &str| vec![("permissions-policy".to_owned(), value.to_owned())];
        let both = header("browsing-topics=(), idle-detection=()");
        assert_eq!(policy("https://other.example/"), both);
        assert_eq!(
            policy("https://cjisonline.com/"),
            header("idle-detection=()")
        );
        assert_eq!(policy("https://all.example/"), []);
        assert_eq!(policy("https://empty.example/"), both);
    }

    #[test]
    fn a_replacement_the_charset_cannot_hold_is_sent_as_utf_8() {
        let rules = modifiers(
            "||site.example^$replace=/ad/\u{1f600}\u{e9}/\n||fits.example^$replace=/ad/\u{e9}/\n",
        );
        let filter = |url: &str| {
            rules
                .filter_body(
                    &BayFilterRequest::new(url, url, "script", "GET"),
                    "text/javascript; charset=windows-1252",
                    b"x='\xe8 ad'",
                )
                .unwrap()
        };
        assert_eq!(filter("https://fits.example/a.js"), b"x='\xe8 \xe9'");
        // The mark outranks the header's charset in every decoder.
        assert_eq!(
            filter("https://site.example/a.js"),
            "\u{feff}x='\u{e8} \u{1f600}\u{e9}'".as_bytes()
        );
    }

    #[test]
    fn random_text_never_stops_the_rules() {
        const PIECES: &[&str] = &[
            "||",
            "@@",
            "*",
            "^",
            "$",
            ",",
            "=",
            "/",
            "\\",
            "|",
            "~",
            "(",
            ")",
            "[",
            "]",
            ":",
            "%",
            "\n",
            "##",
            "a.example",
            "uritransform=",
            "permissions=",
            "replace=",
            "removeparam=",
            "header=",
            "ipaddress=",
            "lan",
            "0.",
            "from=",
            "important",
            "é",
            "猫",
            "😀",
            "\u{212a}",
            "İ",
            "\u{301}",
            "\u{feff}",
            "\u{2028}",
            "\0",
            "$1",
        ];
        let mut state = 0x5eed_2026_u64;
        let mut text = |pieces: usize| {
            (0..pieces)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    PIECES[(state >> 33) as usize % PIECES.len()]
                })
                .collect::<String>()
        };
        for _ in 0..4_000 {
            let rules = modifiers(&format!("{}\n||a.example^${}", text(12), text(8)));
            let (url, body) = (format!("https://a.example/{}", text(6)), text(12));
            request(&rules, &url, "document");
            let page = BayFilterRequest::new(&url, &url, "document", "GET");
            rules.test_response(&page, None, &[]);
            rules.filter_body(&page, "text/html; charset=windows-1252", body.as_bytes());
            is_lan(&body);
        }
    }

    #[test]
    fn lan_covers_the_reserved_ranges() {
        for ip in [
            "0.1.2.3",
            "10.0.0.1",
            "169.254.1.1",
            "::ffff:0.1.2.3",
            "::",
            "fd00::1",
        ] {
            assert!(is_lan(ip), "{ip}");
        }
        for ip in ["1.0.0.1", "0.example", "2606:4700::1"] {
            assert!(!is_lan(ip), "{ip}");
        }
    }

    #[test]
    fn a_urlskip_exception_cancels_the_skip() {
        let rules = modifiers(concat!(
            "||skip.example/out$doc,urlskip=?url\n",
            "@@||skip.example/out?keep$doc,urlskip\n",
        ));
        let skip = |url: &str| request(&rules, url, "document").1;
        assert_eq!(
            skip("https://skip.example/out?url=https%3A%2F%2Fgo.example%2F").as_deref(),
            Some("https://go.example/")
        );
        assert_eq!(
            skip("https://skip.example/out?keep&url=https%3A%2F%2Fgo.example%2F"),
            None
        );
    }

    #[test]
    fn a_response_condition_keeps_its_stand_in() {
        let rules = modifiers("||site.example/a.js$script,redirect=noopjs:5,ipaddress=10.0.0.1\n");
        assert_eq!(rules.stand_ins().collect::<Vec<_>>(), ["noopjs"]);
        let answer = |ip: &str| {
            rules.test_response(
                &BayFilterRequest::new(
                    "https://site.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                ),
                Some(ip),
                &[],
            )
        };
        assert!(answer("10.0.0.1").blocked);
        assert_eq!(answer("10.0.0.1").stand_in.as_deref(), Some("noopjs"));
        assert!(!answer("10.0.0.2").blocked);
        assert_eq!(answer("10.0.0.2").stand_in, None);
    }

    #[test]
    fn entity_domains_ignore_the_public_suffix_and_subdomains() {
        assert!(domain_matches("example.*", "example.co.uk"));
        assert!(domain_matches("example.*", "www.example.com"));
        assert!(!domain_matches("example.*", "example.foo.com"));
        assert!(!domain_matches("example.*", "myexample.com"));
    }

    #[test]
    fn simple_host_and_path_matcher_matches_adblock_engine_exactly() {
        let cases = [
            ("||youtube.com/youtubei/v1/get_watch?", "xhr,1p"),
            ("||site.example/ads/banner.js", "script,3p"),
            (
                "||cdn.example/js/track",
                "script,domain=news.example|~skip.news.example",
            ),
            ("||site.example/", "doc"),
        ];
        for (pattern, options) in cases {
            let kept: Vec<&str> = options.split(',').collect();
            let line = matcher_line(pattern, &kept, false);
            let ParsedLine::Network(filter) =
                parse_filter(&line, false, ParseOptions::default()).unwrap()
            else {
                panic!("expected network filter for {line}");
            };
            let matcher = try_simple_matcher(filter, &kept)
                .unwrap_or_else(|| panic!("expected Simple matcher for {line}"));
            let engine = build_engine(&line);
            let urls = [
                "https://youtube.com/youtubei/v1/get_watch?v=1",
                "https://www.youtube.com/YouTubeI/v1/get_watch?v=1",
                "https://youtube.com./youtubei/v1/get_watch?v=1",
                "https://youtube.com:443/youtubei/v1/get_watch?v=1",
                "https://youtube.com.evil.com/youtubei/v1/get_watch?v=1",
                "https://youtube.com.youtube.com/youtubei/v1/get_watch?v=1",
                "https://notyoutube.com/youtubei/v1/get_watch?v=1",
                "https://site.example/ads/banner.js?x=1",
                "https://sub.site.example/ADS/BANNER.JS",
                "https://site.example/other.js",
                "https://cdn.example/js/track/pixel.js",
                "https://site.example/",
                "https://site.example/page",
            ];
            let sources = [
                "https://youtube.com/",
                "https://news.example/",
                "https://skip.news.example/",
                "https://site.example/",
            ];
            for url in urls {
                for source in sources {
                    for kind in ["document", "script", "xmlhttprequest", "image"] {
                        let req = Request::new(url, source, kind, "GET").unwrap();
                        assert_eq!(
                            matcher.matches(&req),
                            engine.check_network_request(&req).should_block(),
                            "rule={line} url={url} source={source} kind={kind}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_lazy_regexes_never_falsely_match_or_apply() {
        let rules = modifiers(concat!(
            "||site.example^$removeparam=~/[unclosed/\n",
            "||site.example^$removeparam=/[unclosed/\n",
            "||site.example^$header=server:~/[unclosed/\n",
            "||site.example^$header=server:/[unclosed/\n",
            "||site.example^$replace=/[unclosed/replacement/\n",
            "||site.example^$doc,urlskip=/[unclosed/\n",
            "||site.example^$doc,uritransform=/[unclosed/replacement/\n",
            "||site.example^$ipaddress=/[unclosed/\n",
            "site.example##^script:has-text(/[unclosed/)\n",
        ));
        let hop = BayFilterRequest::new(
            "https://site.example/?a=1&b=2",
            "https://site.example/",
            "document",
            "GET",
        );
        assert_eq!(rules.request(&hop, false, None), (false, None, false));
        // Header absent AND header present: negated invalid regex must never block.
        assert!(!rules.test_response(&hop, Some("1.2.3.4"), &[]).blocked);
        assert!(
            !rules
                .test_response(
                    &hop,
                    Some("1.2.3.4"),
                    &[("Server".to_owned(), "nginx".to_owned())],
                )
                .blocked
        );
        // Invalid $replace regex must not report a matching replace directive or modify body.
        let script_hop = BayFilterRequest::new(
            "https://site.example/app.js",
            "https://site.example/",
            "script",
            "GET",
        );
        assert!(!rules.body_filter_applies(&script_hop, 200, "application/javascript", ""));
        assert!(
            rules
                .filter_body(&script_hop, "application/javascript", b"hello")
                .is_none()
        );
        assert!(
            rules
                .filter_body(&hop, "text/html", b"<script>hello</script>")
                .is_none()
        );
    }

    #[test]
    fn url_index_buckets_positive_domains_and_subdomains_out_of_fallback() {
        let rules = modifiers(concat!(
            "*$header=x-ad:1,domain=a.example|b.org\n",
            "*$permissions=interest-cohort=(),from=c.example\n",
            "*$replace=/ad/ok/,domain=d.example|~skip.d.example\n",
            "*$removeparam=/^trk_/,domain=e.example\n",
            "/(.*\\/old)(.*)/$doc,uritransform=/old/new/,domain=f.example\n",
            "*$script,strict3p,domain=g.example\n",
            "*$script,requestheader=Cookie:*ad*,domain=h.example\n",
        ));
        assert!(rules.index.responses.fallback.is_empty());
        assert!(rules.index.replaces.fallback.is_empty());
        assert!(rules.index.removeparams.fallback.is_empty());
        assert!(rules.index.transforms.fallback.is_empty());
        assert!(rules.index.blocks.fallback.is_empty());
        assert!(rules.index.request_headers.fallback.is_empty());

        // Exact host & subdomain hits; unrelated and empty source miss completely.
        let hdr = [("x-ad".to_owned(), "1".to_owned())];
        for (source, blocked) in [
            ("https://a.example/", true),
            ("https://sub.a.example/", true),
            ("https://deep.sub.b.org/", true),
            ("https://nota.example/", false),
            ("https://other.test/", false),
            ("", false),
        ] {
            let hop = BayFilterRequest::new("https://cdn.test/x.js", source, "script", "GET");
            assert_eq!(
                rules.test_response(&hop, None, &hdr).blocked,
                blocked,
                "source={source}"
            );
            if !blocked {
                assert!(
                    rules
                        .index
                        .responses
                        .candidates_for(&rules.rules, &hop, None, None)
                        .is_empty(),
                    "unrelated source {source} should yield 0 candidates"
                );
            }
        }

        // Mixed positive + negated domain: `d.example` and `www.d.example` match;
        // `skip.d.example` and `other.test` do not.
        for (source, applies) in [
            ("https://d.example/", true),
            ("https://www.d.example/", true),
            ("https://skip.d.example/", false),
            ("https://sub.skip.d.example/", false),
            ("https://other.test/", false),
        ] {
            let hop = BayFilterRequest::new("https://cdn.test/app.js", source, "script", "GET");
            assert_eq!(
                rules.body_filter_applies(&hop, 200, "application/javascript", ""),
                applies,
                "source={source}"
            );
        }

        // Permissions (`from=c.example`), removeparam, uritransform, strict3p, requestheader.
        let perm_hit = BayFilterRequest::new(
            "https://c.example/",
            "https://sub.c.example/",
            "document",
            "GET",
        );
        assert!(!rules.test_response(&perm_hit, None, &[]).headers.is_empty());
        let perm_miss = BayFilterRequest::new(
            "https://other.test/",
            "https://other.test/",
            "document",
            "GET",
        );
        assert!(
            rules
                .test_response(&perm_miss, None, &[])
                .headers
                .is_empty()
        );

        let prune_hit = BayFilterRequest::new(
            "https://cdn.test/?trk_a=1&keep=2",
            "https://sub.e.example/",
            "xhr",
            "GET",
        );
        assert_eq!(
            rules.request(&prune_hit, false, None).1.as_deref(),
            Some("https://cdn.test/?keep=2")
        );
        let prune_miss = BayFilterRequest::new(
            "https://cdn.test/?trk_a=1&keep=2",
            "https://other.test/",
            "xhr",
            "GET",
        );
        assert_eq!(rules.request(&prune_miss, false, None).1, None);

        let xform_hit = BayFilterRequest::new(
            "https://f.example/old/x",
            "https://sub.f.example/",
            "document",
            "GET",
        );
        assert_eq!(
            rules.request(&xform_hit, false, None).1.as_deref(),
            Some("https://f.example/new/x")
        );
        let xform_miss = BayFilterRequest::new(
            "https://f.example/old/x",
            "https://other.test/",
            "document",
            "GET",
        );
        assert_eq!(rules.request(&xform_miss, false, None).1, None);

        let blk_hit = BayFilterRequest::new(
            "https://cdn.test/a.js",
            "https://sub.g.example/",
            "script",
            "GET",
        );
        assert!(rules.request(&blk_hit, false, None).0);
        let blk_miss = BayFilterRequest::new(
            "https://cdn.test/a.js",
            "https://other.test/",
            "script",
            "GET",
        );
        assert!(!rules.request(&blk_miss, false, None).0);

        let rh_hit = BayFilterRequest::new(
            "https://cdn.test/a.js",
            "https://sub.h.example/",
            "script",
            "GET",
        );
        assert!(
            rules.request_headers_blocked(&rh_hit, &[("Cookie".to_owned(), "x=ad".to_owned())])
        );
        let rh_miss = BayFilterRequest::new(
            "https://cdn.test/a.js",
            "https://other.test/",
            "script",
            "GET",
        );
        assert!(
            !rules.request_headers_blocked(&rh_miss, &[("Cookie".to_owned(), "x=ad".to_owned())])
        );
    }

    #[test]
    fn url_index_buckets_entity_domains_and_keeps_negated_only_in_fallback() {
        let rules = modifiers(concat!(
            "*$replace=/ad/ok/,domain=google.*\n",
            "*$replace=/ad/ok/,from=example.*|other.test\n",
            "*$replace=/ad/ok/,domain=~excluded.test\n",
            "*$replace=/ad/ok/,domain=wild*card.test\n",
        ));
        // Rules 0 and 1 are entity/host-bucketed; rules 2 (negated-only) and 3 (wildcard) stay in fallback.
        assert_eq!(rules.index.replaces.fallback, &[2, 3]);
        assert!(
            rules
                .index
                .replaces
                .source_entities
                .contains_key(&adblock::utils::fast_hash("google"))
        );
        assert!(
            rules
                .index
                .replaces
                .source_entities
                .contains_key(&adblock::utils::fast_hash("example"))
        );

        let cands = |source: &str| {
            let hop = BayFilterRequest::new("https://cdn.test/a.js", source, "script", "GET");
            rules
                .index
                .replaces
                .candidates_for(&rules.rules, &hop, None, None)
                .into_owned()
        };
        assert_eq!(cands("https://www.google.co.uk/"), vec![0, 2, 3]);
        assert_eq!(cands("https://google.com/"), vec![0, 2, 3]);
        assert_eq!(cands("https://mygoogle.com/"), vec![2, 3]);
        assert_eq!(cands("https://www.example.co.uk/"), vec![1, 2, 3]);
        assert_eq!(cands("https://other.test/"), vec![1, 2, 3]);
        assert_eq!(cands("https://unrelated.org/"), vec![2, 3]);

        // Negated-only rule still applies on non-excluded and empty sources, and skips excluded.
        let excluded_hop = BayFilterRequest::new(
            "https://cdn.test/a.js",
            "https://sub.excluded.test/",
            "script",
            "GET",
        );
        assert!(!rules.body_filter_applies(&excluded_hop, 200, "application/javascript", ""));
        let allowed_hop = BayFilterRequest::new(
            "https://cdn.test/a.js",
            "https://unrelated.org/",
            "script",
            "GET",
        );
        assert!(rules.body_filter_applies(&allowed_hop, 200, "application/javascript", ""));
        let empty_src_hop = BayFilterRequest::new("https://cdn.test/a.js", "", "script", "GET");
        assert!(rules.body_filter_applies(&empty_src_hop, 200, "application/javascript", ""));
    }

    #[test]
    fn prefilter_distinguishes_leading_slash_paths_from_complete_regexes() {
        assert!(matches!(
            Prefilter::of("/ads/script.js"),
            Prefilter::Contains(ref s) if s == "/ads/script.js"
        ));
        assert!(matches!(
            Prefilter::of("/_next/static/chunks/*.js^"),
            Prefilter::Contains(ref s) if s == "/_next/static/chunks/"
        ));
        assert!(matches!(
            Prefilter::of("/Proxy.ashx?*&GR_URL=http"),
            Prefilter::Contains(ref s) if s == "/proxy.ashx"
        ));
        // Complete regexes start AND end with `/`: must stay `Prefilter::Always` so alternation
        // or quantifiers are never misclassified as mandatory path literals.
        assert!(matches!(Prefilter::of("/ads/tracking/"), Prefilter::Always));
        assert!(matches!(Prefilter::of("/foo.*bar/"), Prefilter::Always));
        assert!(matches!(
            Prefilter::of("/alpha_long|beta/"),
            Prefilter::Always
        ));

        let rules = modifiers(concat!(
            "/ads/script.js$script,header=x-ad:1\n",
            "/alpha_long|beta/$script,header=x-re:1\n",
            "/ads/tracking/$script,header=x-trk:1\n",
        ));
        // `/ads/script.js` is indexed in literal_rules; the two `/regex/` rules stay in fallback.
        assert_eq!(rules.index.responses.literal_rules, &[0]);
        assert_eq!(rules.index.responses.fallback, &[1, 2]);

        let hop_beta = BayFilterRequest::new(
            "https://site.example/beta",
            "https://site.example/",
            "script",
            "GET",
        );
        assert!(
            rules
                .test_response(&hop_beta, None, &[("x-re".to_owned(), "1".to_owned())])
                .blocked
        );
        // Complete regex `/ads/tracking/` strips outer slashes and matches without trailing `/`.
        let hop_trk = BayFilterRequest::new(
            "https://site.example/x/ads/tracking",
            "https://site.example/",
            "script",
            "GET",
        );
        assert!(
            rules
                .test_response(&hop_trk, None, &[("x-trk".to_owned(), "1".to_owned())])
                .blocked
        );
        let hop_path = BayFilterRequest::new(
            "https://site.example/ads/script.js",
            "https://site.example/",
            "script",
            "GET",
        );
        assert!(
            rules
                .test_response(&hop_path, None, &[("x-ad".to_owned(), "1".to_owned())])
                .blocked
        );
    }

    #[test]
    fn url_index_preserves_list_order_across_all_bucket_types_and_deduplicates() {
        let rules = modifiers(concat!(
            "||shop.example/old$doc,uritransform=/old/first/\n",
            "*$doc,uritransform=/old/second/,domain=sub.site.example|site.example\n",
            "$doc,uritransform=/old/third/\n",
            "/old/path$doc,uritransform=/old/fourth/,domain=site.example|site.example\n",
            "*$doc,uritransform=/old/fifth/,domain=site.*|site.example\n",
        ));
        let hop = BayFilterRequest::new(
            "https://shop.example/old/path",
            "https://sub.site.example/",
            "document",
            "GET",
        );
        assert_eq!(
            &*rules
                .index
                .transforms
                .candidates_for(&rules.rules, &hop, None, None),
            &[0, 1, 2, 3, 4]
        );
        assert_eq!(
            rules.request(&hop, false, None).1.as_deref(),
            Some("https://shop.example/first/path")
        );

        // Single-bucket zero-alloc borrowed path when fallback is empty.
        let scoped_only = modifiers(concat!(
            "*$doc,uritransform=/old/one/,domain=only.example\n",
            "*$doc,uritransform=/old/two/,domain=only.example\n",
        ));
        let single_hop = BayFilterRequest::new(
            "https://cdn.test/old",
            "https://only.example/",
            "document",
            "GET",
        );
        let cands = scoped_only.index.transforms.candidates_for(
            &scoped_only.rules,
            &single_hop,
            None,
            None,
        );
        assert!(matches!(cands, Cow::Borrowed(&[0, 1])));
    }

    #[test]
    fn ip_literal_response_rules_index_out_of_fallback_and_honor_exceptions() {
        let rules = modifiers(concat!(
            "*$doc,ipaddress=185.100.85.248\n",
            "/^https?:\\/\\/[^\\/]+\\/[a-z]{4}\\.js$/$script,ipaddress=199.59.243.228\n",
            "@@||ok.example^$doc,ipaddress=185.100.85.248\n",
        ));
        assert!(rules.index.responses.fallback.is_empty());

        let doc = BayFilterRequest::new(
            "https://bad.example/",
            "https://bad.example/",
            "document",
            "GET",
        );
        assert!(
            rules
                .index
                .responses
                .candidates_for(&rules.rules, &doc, None, Some("1.1.1.1"))
                .is_empty()
        );
        assert!(
            rules
                .index
                .responses
                .candidates_for(&rules.rules, &doc, None, None)
                .is_empty()
        );
        assert!(
            rules
                .test_response(&doc, Some("185.100.85.248"), &[])
                .blocked
        );
        assert!(!rules.test_response(&doc, Some("1.1.1.1"), &[]).blocked);

        let ok_doc = BayFilterRequest::new(
            "https://ok.example/",
            "https://ok.example/",
            "document",
            "GET",
        );
        assert!(
            !rules
                .test_response(&ok_doc, Some("185.100.85.248"), &[])
                .blocked
        );

        let script = BayFilterRequest::new(
            "https://cdn.example/abcd.js",
            "https://site.example/",
            "script",
            "GET",
        );
        assert!(
            rules
                .test_response(&script, Some("199.59.243.228"), &[])
                .blocked
        );
        assert!(!rules.test_response(&script, Some("1.1.1.1"), &[]).blocked);
    }

    #[test]
    fn expanded_simple_matcher_matches_adblock_engine_differentially() {
        let cases = [
            ("*", "script,domain=a.example|~sub.a.example"),
            ("*", "doc,from=~localhost|~127.0.0.1"),
            ("|https://", "script,3p"),
            ("|http://", "doc"),
            ("/ads/banner.js", "script"),
            ("/theme/002/app.js|", "script,1p"),
            ("|https://site.example/exact|", "xhr"),
            ("|https://site.example/prefix", "xhr,method=post"),
            ("/\\/m\\/js(?:drive|v)\\.js\\b/", "script,1p"),
            (
                "/^https:\\/\\/[a-z]+\\.example\\/Case\\.js$/",
                "script,match-case",
            ),
            ("/^https:\\/\\/[a-z]+\\.example\\/case\\.js$/", "script"),
            ("/^(?=lookahead)https:/", "script"),
            ("||site.example^", "xhr,method=~get"),
            ("*", "script,domain=google.*"),
            ("*", "script,domain=Example.COM"),
        ];
        let urls = [
            "https://site.example/ads/banner.js",
            "https://site.example/ADS/BANNER.JS?v=1",
            "https://site.example/theme/002/app.js",
            "https://site.example/theme/002/app.js?extra=1",
            "https://site.example/exact",
            "https://site.example/prefix/more",
            "https://site.example/m/jsdrive.js",
            "https://site.example/Case.js",
            "https://site.example/case.js",
            "http://site.example/case.js",
        ];
        let sources = [
            "https://site.example/",
            "https://a.example/",
            "https://sub.a.example/",
            "https://sub.a.example./",
            "https://localhost/",
            "https://www.google.co.uk/",
            "https://example.com/",
            "",
        ];
        for (pattern, options) in cases {
            let kept: Vec<&str> = options.split(',').collect();
            let line = matcher_line(pattern, &kept, false);
            let ParsedLine::Network(filter) =
                parse_filter(&line, false, ParseOptions::default()).unwrap()
            else {
                panic!("expected network filter for {line}");
            };
            let matcher = try_simple_matcher(filter, &kept)
                .unwrap_or_else(|| panic!("expected Simple matcher for {line}"));
            let engine = build_engine(&line);
            for url in urls {
                for source in sources {
                    for kind in ["document", "script", "xmlhttprequest", "image"] {
                        for method in ["GET", "POST", "HEAD", "PUT"] {
                            let req = Request::new(url, source, kind, method).unwrap();
                            assert_eq!(
                                matcher.matches(&req),
                                engine.check_network_request(&req).should_block(),
                                "rule={line} url={url} source={source} kind={kind} method={method}"
                            );
                        }
                    }
                }
            }
        }
    }
}
