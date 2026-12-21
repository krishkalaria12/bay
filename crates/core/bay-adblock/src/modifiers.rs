//! uBO's modifier options adblock-rust 0.13 doesn't know: lifted out of the list before the engine
//! sees them and applied here (`$urlskip`, `$uritransform`, `$removeparam`, `$header`, `$ipaddress`,
//! `$permissions`, `$strict1p`/`$strict3p`, `$replace`, `$requestheader`, `$cname`, `##^selector`,
//! `##^responseheader(...)`, generic `#@#` exceptions).

use std::sync::Mutex;

use adblock::Engine;
use adblock::request::Request;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::adapt::{is_not_network_rule, split_rule};
use crate::blocker::{engine_from_rules, lock};
use crate::body;
use crate::html::{self, HtmlRules, HtmlSpec};
use crate::removeparam::is_type_option;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    #[serde(default)]
    pub rules: Vec<RuleSpec>,
    #[serde(default)]
    pub response_headers: Vec<ResponseHeaderSpec>,
    #[serde(default)]
    pub cosmetic_exceptions: Vec<String>,
    #[serde(default)]
    pub html_rules: Vec<HtmlSpec>,
    /// Plain `@@` exceptions for `$header`/`$ipaddress` rules (kept in the main list too).
    #[serde(default)]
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

#[derive(Clone, Copy)]
#[repr(usize)]
enum Stage {
    Transform,
    RemoveParam,
    UrlSkip,
    Block,
    Response,
    Replace,
    RequestHeader,
    Cname,
}

const STAGE_COUNT: usize = 8;

enum ModifierKind {
    Transform(RegexReplace),
    RemoveParam {
        prune: Prune,
        key: String,
    },
    UrlSkip {
        skip: Option<UrlSkip>,
        key: String,
    },
    Block,
    Response {
        header: Option<HeaderCheck>,
        ip: Option<IpCheck>,
        stand_in: Option<String>,
    },
    Permissions(String),
    Replace {
        replace: Option<RegexReplace>,
        key: String,
    },
    RequestHeader(HeaderCheck),
    Cname,
}

impl ModifierKind {
    fn stage(&self) -> Stage {
        match self {
            Self::Transform(_) => Stage::Transform,
            Self::RemoveParam { .. } => Stage::RemoveParam,
            Self::UrlSkip { .. } => Stage::UrlSkip,
            Self::Block => Stage::Block,
            Self::Response { .. } | Self::Permissions(_) => Stage::Response,
            Self::Replace { .. } => Stage::Replace,
            Self::RequestHeader(_) => Stage::RequestHeader,
            Self::Cname => Stage::Cname,
        }
    }
}

struct Rule {
    matcher: RuleMatcher,
    exception: bool,
    important: bool,
    types: u16,
    prefilter: Prefilter,
    strict_party: Option<bool>,
    kind: ModifierKind,
}

impl Rule {
    fn matches(&self, ctx: &ReqCtx) -> bool {
        (self.types & ctx.kind_bit != 0) && self.matches_untyped(ctx)
    }

    fn matches_untyped(&self, ctx: &ReqCtx) -> bool {
        self.prefilter.matches(&ctx.lower)
            && self
                .strict_party
                .is_none_or(|sp| (ctx.request_host == ctx.source_host) == sp)
            && ctx
                .request
                .as_ref()
                .is_some_and(|r| self.matcher.matches(r))
    }
}

struct ReqCtx {
    lower: String,
    source_host: String,
    request_host: String,
    kind_bit: u16,
    request: Option<Request>,
}

impl ReqCtx {
    fn new(url: &str, source: &str, kind: &str, method: &str) -> Self {
        Self {
            lower: url.to_ascii_lowercase(),
            source_host: host_of(source),
            request_host: host_of(url),
            kind_bit: type_bit(kind),
            request: Request::new(url, source, kind, method).ok(),
        }
    }
}

enum RuleMatcher {
    All,
    Engine(Box<Mutex<Engine>>),
}

impl RuleMatcher {
    fn matches(&self, request: &Request) -> bool {
        match self {
            Self::All => request.is_supported,
            Self::Engine(engine) => lock(engine).check_network_request(request).should_block(),
        }
    }
}

pub struct Modifiers {
    spec: Spec,
    stages: [Vec<Rule>; STAGE_COUNT],
    exceptions: Mutex<Engine>,
    html: HtmlRules,
}

/// What a response gets, and whether it is blocked.
#[derive(Default, Serialize)]
pub struct ResponseMatch {
    pub blocked: bool,
    /// Resource name for `$redirect=` on a condition rule; [`crate::Blocker::response`] resolves it to a data URL.
    pub stand_in: Option<String>,
    pub headers: Vec<(String, String)>,
    pub removed_headers: Vec<String>,
}

const TYPE_DOCUMENT: u16 = 1 << 0;
const TYPE_SUBDOCUMENT: u16 = 1 << 1;
const ALL_TYPES: u16 = (1 << 12) - 1;

fn type_bit(kind: &str) -> u16 {
    1 << match kind {
        "document" | "doc" => 0,
        "subdocument" | "frame" => 1,
        "script" => 2,
        "image" => 3,
        "stylesheet" | "css" => 4,
        "object" => 5,
        "xmlhttprequest" | "xhr" => 6,
        "ping" | "beacon" => 7,
        "websocket" => 8,
        "media" => 9,
        "font" => 10,
        _ => 11,
    }
}

/// A cheap substring gate before an engine lookup.
enum Prefilter {
    Always,
    Contains(String),
}

impl Prefilter {
    fn matches(&self, url_lower: &str) -> bool {
        match self {
            Self::Always => true,
            Self::Contains(needle) => url_lower.contains(needle),
        }
    }

    fn of(pattern: &str) -> Self {
        let pattern = pattern.trim();
        if let Some(host) = pattern.strip_prefix("||") {
            let host = host.split(['/', '^', '?', '|', '*']).next().unwrap_or("");
            return if host.len() >= 3 && host.is_ascii() {
                Self::Contains(host.to_ascii_lowercase())
            } else {
                Self::Always
            };
        }
        let literal: String = pattern
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | '='))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if literal.len() >= 6 && !pattern.starts_with('/') {
            Self::Contains(literal)
        } else {
            Self::Always
        }
    }
}

fn filterable_mime(mime: &str) -> bool {
    mime != "text/event-stream"
        && (mime.starts_with("text/")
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
            ))
}

fn body_mime(content_type: &str, kind: &str) -> String {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match (mime.is_empty(), kind) {
        (false, _) => mime,
        (true, "script") => "text/javascript".to_owned(),
        (true, "stylesheet") => "text/css".to_owned(),
        (true, _) => "text/plain".to_owned(),
    }
}

fn is_html(mime: &str) -> bool {
    matches!(mime, "text/html" | "application/xhtml+xml")
}

struct UrlSkip {
    steps: Vec<Step>,
    allow_blocked: bool,
}

#[derive(Clone)]
enum Step {
    Param(String),
    ParamAt(usize),
    Hash,
    Regex(Pattern),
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
                _ if step.starts_with('&') => steps.push(Step::ParamAt(
                    step[1..].parse::<usize>().ok()?.checked_sub(1)?,
                )),
                _ if step.starts_with('/') => {
                    let pattern = step.strip_prefix('/')?.strip_suffix('/')?;
                    steps.push(Step::Regex(Pattern::new(pattern, "")?));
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
                    let parsed = parse_url_lenient(&out)?;
                    let (_, val) = parsed
                        .query_pairs()
                        .filter(|(k, v)| !k.is_empty() || !v.is_empty())
                        .find(|(k, _)| k == name)?;
                    val.replace(' ', "%20")
                }
                Step::ParamAt(index) => parse_url_lenient(&out)?
                    .query_pairs()
                    .filter(|(k, v)| !k.is_empty() || !v.is_empty())
                    .nth(*index)?
                    .0
                    .into_owned(),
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

/// Shared `/pattern/replacement/flags` directive for `$uritransform` and `$replace`.
struct RegexReplace {
    re: Pattern,
    replacement: Template,
    global: bool,
}

impl RegexReplace {
    fn parse(value: &str, rule_pattern: Option<&str>) -> Option<Self> {
        let (pattern, rest) = delimited(value, '/')?;
        let (replacement, flags) = rest
            .strip_prefix('/')
            .map(|flags| ("", flags))
            .or_else(|| until(rest, '/'))?;
        let pattern = if pattern.is_empty() {
            rule_pattern?.strip_prefix('/')?.strip_suffix('/')?
        } else {
            pattern
        };
        Some(Self {
            re: Pattern::new(pattern, flags)?,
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
    Regex { re: Pattern, not: bool },
}

impl Prune {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Some(Self::All);
        }
        let (not, value) = strip_negation(value);
        if let Some((pattern, flags)) = delimited(value, '/') {
            return Some(Self::Regex {
                re: Pattern::new(pattern, flags)?,
                not,
            });
        }
        if let Some(pattern) = value.strip_prefix('|') {
            return Some(Self::Regex {
                re: Pattern::new(&format!("^{pattern}"), "i")?,
                not,
            });
        }
        if value.contains('|') || value.is_empty() {
            return None;
        }
        Some(Self::Name {
            name: value.to_owned(),
            not,
        })
    }

    fn matches(&self, key: &str, raw_value: &str) -> bool {
        match self {
            Self::All => true,
            Self::Name { name, not } => (key == name) != *not,
            Self::Regex { re, not } => {
                let value = percent_decode_str(raw_value).decode_utf8_lossy();
                re.is_match(&format!("{key}={value}")) != *not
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
    Regex(Pattern),
}

impl HeaderCheck {
    fn parse(value: &str) -> Option<Self> {
        let (name, rest) = value.split_once(':').unwrap_or((value, ""));
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        let (not, rest) = strip_negation(rest);
        let rest = rest.trim();
        let value = if rest.is_empty() {
            ValueCheck::Empty
        } else if let Some((pattern, flags)) = delimited(rest, '/') {
            ValueCheck::Regex(Pattern::new(pattern, flags)?)
        } else if rest.contains(['*', '?']) {
            ValueCheck::Regex(compile_glob(rest, ".?", false)?)
        } else {
            ValueCheck::Literal(rest.to_ascii_lowercase())
        };
        Some(Self { name, value, not })
    }

    fn matches(&self, headers: &[(String, String)]) -> bool {
        let Some((_, value)) = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&self.name))
        else {
            return self.not;
        };
        match &self.value {
            ValueCheck::Empty => true,
            ValueCheck::Literal(lit) => value.to_ascii_lowercase().contains(lit) != self.not,
            ValueCheck::Regex(re) => re.is_match(value) != self.not,
        }
    }
}

enum IpCheck {
    Literal(String),
    Prefix(String),
    Lan,
    Loopback,
    Regex(Pattern),
}

impl IpCheck {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if let Some((pattern, flags)) = delimited(value, '/') {
            return Some(Self::Regex(Pattern::new(pattern, flags)?));
        }
        match value {
            "" => None,
            "lan" => Some(Self::Lan),
            "loopback" => Some(Self::Loopback),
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

fn is_lan(ip: &str) -> bool {
    let is_local_v4 =
        |v4: std::net::Ipv4Addr| v4.is_private() || v4.is_loopback() || v4.is_link_local();
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => is_local_v4(v4),
        Ok(std::net::IpAddr::V6(v6)) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || v6.to_ipv4_mapped().is_some_and(is_local_v4)
        }
        Err(_) => ip.starts_with("0."),
    }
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
    pub list: String,
    pub spec: Spec,
}

fn option_name(option: &str) -> &str {
    option
        .trim_start_matches('~')
        .split('=')
        .next()
        .unwrap_or("")
        .trim()
}

/// Lifts this module's rules out of a list before the engine parses it.
pub fn extract(list: &str, trusted: bool) -> Extracted {
    let mut extracted = Extracted {
        list: String::with_capacity(list.len()),
        spec: Spec::default(),
    };
    for line in list.lines() {
        let line = line.trim_end();
        if is_not_network_rule(line) {
            if let Some(sel) = line.strip_prefix("#@#")
                && !sel.is_empty()
                && !sel.starts_with('^')
            {
                extracted.spec.cosmetic_exceptions.push(sel.to_owned());
                continue;
            }
            if let Some(rule) = response_header_rule(line) {
                extracted.spec.response_headers.push(rule);
                continue;
            }
            if let Some(rule) = HtmlSpec::parse(line) {
                extracted.spec.html_rules.push(rule);
                continue;
            }
        } else if split_rule(line.strip_prefix("@@").unwrap_or(line))
            .is_some_and(|(_, opts)| opts.iter().any(|o| Action::of(option_name(o)).is_some()))
        {
            extracted.spec.rules.push(RuleSpec {
                line: line.to_owned(),
                trusted,
            });
            continue;
        } else if is_plain_exception(line) {
            extracted.spec.exceptions.push(line.to_owned());
        }
        extracted.list.push_str(line);
        extracted.list.push('\n');
    }
    extracted
}

fn is_plain_exception(line: &str) -> bool {
    let Some(body) = line.strip_prefix("@@") else {
        return false;
    };
    let Some((_, options)) = split_rule(body) else {
        return true;
    };
    !options.iter().any(|opt| {
        matches!(
            option_name(opt),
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

impl Modifiers {
    pub fn new(spec: Spec) -> Self {
        let mut stages: [Vec<Rule>; STAGE_COUNT] = Default::default();
        for rule in spec.rules.iter().filter_map(parse_rule) {
            stages[rule.kind.stage() as usize].push(rule);
        }
        let exceptions = Mutex::new(build_exceptions(&spec.exceptions));
        let html = HtmlRules::new(spec.html_rules.clone());
        Self {
            spec,
            stages,
            exceptions,
            html,
        }
    }

    fn stage(&self, stage: Stage) -> &[Rule] {
        &self.stages[stage as usize]
    }

    fn is_plain_excepted(&self, request: Option<&Request>) -> bool {
        request.is_some_and(|req| {
            lock(&self.exceptions)
                .check_network_request(req)
                .should_block()
        })
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.stages.iter().all(Vec::is_empty)
            && self.spec.response_headers.is_empty()
            && self.spec.cosmetic_exceptions.is_empty()
            && self.spec.exceptions.is_empty()
    }

    pub fn has_response_rules(&self) -> bool {
        !self.spec.response_headers.is_empty() || !self.stage(Stage::Response).is_empty()
    }

    pub fn stand_ins(&self) -> impl Iterator<Item = &str> {
        self.stage(Stage::Response)
            .iter()
            .filter_map(|rule| match &rule.kind {
                ModifierKind::Response { stand_in, .. } => stand_in.as_deref(),
                _ => None,
            })
    }

    pub fn has_request_header_rules(&self) -> bool {
        !self.stage(Stage::RequestHeader).is_empty()
    }

    pub fn has_body_rules(&self) -> bool {
        !self.html.is_empty()
            || self
                .stage(Stage::Replace)
                .iter()
                .any(|rule| !rule.exception)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn body_filter_applies(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
        status: i32,
        content_type: &str,
        content_disposition: &str,
    ) -> bool {
        let host = host_of(url);
        if matches!(status, 0 | 206)
            || host.is_empty()
            || !matches!(method, "GET" | "POST")
            || matches!(kind, "font" | "image" | "media" | "websocket")
            || (!content_disposition.is_empty()
                && !content_disposition
                    .get(..6)
                    .is_some_and(|s| s.eq_ignore_ascii_case("inline")))
        {
            return false;
        }
        let mime = body_mime(content_type, kind);
        filterable_mime(&mime)
            && (!self.replaces_for(url, source, kind, method).is_empty()
                || (is_html(&mime) && self.html.applies(&host)))
    }

    pub fn filter_body(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
        content_type: &str,
        body: &[u8],
    ) -> Option<Vec<u8>> {
        let mime = body_mime(content_type, kind);
        if !filterable_mime(&mime) || body.len() > body::MAX_BODY {
            return None;
        }
        let encoding = body::charset(content_type, &mime, body)?;
        let (decoded, _, malformed) = encoding.decode(body);
        if malformed && encoding != encoding_rs::UTF_8 {
            return None;
        }
        let mut text = decoded.into_owned();
        let mut changed = false;
        for replace in self.replaces_for(url, source, kind, method) {
            if let Some(replaced) = replace.apply(&text) {
                text = replaced;
                changed = true;
            }
        }
        if is_html(&mime) {
            let host = host_of(url);
            if self.html.applies(&host) {
                let mut document = scraper::Html::parse_document(&text);
                if html::filter(&mut document, &self.html.for_host(&host)) {
                    text = document.html();
                    changed = true;
                }
            }
        }
        changed.then(|| body::encode(&text, encoding))
    }

    fn replaces_for(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
    ) -> Vec<&RegexReplace> {
        let rules = self.stage(Stage::Replace);
        if rules.is_empty() {
            return Vec::new();
        }
        let ctx = ReqCtx::new(url, source, kind, method);
        let matched: Vec<&Rule> = rules.iter().filter(|r| r.matches(&ctx)).collect();
        let excepted: Vec<&str> = matched
            .iter()
            .filter(|r| r.exception)
            .filter_map(|r| match &r.kind {
                ModifierKind::Replace { key, .. } => Some(key.as_str()),
                _ => None,
            })
            .collect();
        matched
            .iter()
            .filter_map(|r| match &r.kind {
                ModifierKind::Replace {
                    replace: Some(rep),
                    key,
                } if !r.exception
                    && (r.important
                        || !excepted.iter().any(|k| k.is_empty() || *k == key.as_str())) =>
                {
                    Some(rep)
                }
                _ => None,
            })
            .collect()
    }

    pub fn request_header_names(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
    ) -> Vec<String> {
        let mut names: Vec<String> = self
            .request_header_rules_for(url, source, kind, method)
            .into_iter()
            .filter_map(|r| match &r.kind {
                ModifierKind::RequestHeader(check) => Some(check.name.clone()),
                _ => None,
            })
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn request_headers_blocked(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
        headers: &[(String, String)],
    ) -> bool {
        let mut blocked = false;
        for rule in self.request_header_rules_for(url, source, kind, method) {
            if let ModifierKind::RequestHeader(check) = &rule.kind
                && check.matches(headers)
            {
                if rule.exception {
                    return false;
                }
                blocked = true;
            }
        }
        blocked && !self.is_plain_excepted(Request::new(url, source, kind, method).ok().as_ref())
    }

    fn request_header_rules_for(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
    ) -> Vec<&Rule> {
        let rules = self.stage(Stage::RequestHeader);
        if rules.is_empty() {
            return Vec::new();
        }
        let ctx = ReqCtx::new(url, source, kind, method);
        rules.iter().filter(|r| r.matches(&ctx)).collect()
    }

    pub fn cname_excepted(&self, document: &str) -> bool {
        let rules = self.stage(Stage::Cname);
        if rules.is_empty() {
            return false;
        }
        let ctx = ReqCtx::new(document, document, "document", "GET");
        rules.iter().any(|r| r.matches_untyped(&ctx))
    }

    pub fn cosmetic_exceptions(&self) -> &[String] {
        &self.spec.cosmetic_exceptions
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    pub fn request(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
        mut blocked: bool,
        rewrite: Option<String>,
    ) -> (bool, Option<String>, bool) {
        if [
            Stage::Transform,
            Stage::RemoveParam,
            Stage::UrlSkip,
            Stage::Block,
        ]
        .iter()
        .all(|&s| self.stage(s).is_empty())
        {
            return (blocked, rewrite, false);
        }
        let ctx = ReqCtx::new(url, source, kind, method);
        let finish_rewrite = |rewritten: String| {
            let any_origin = !same_origin(url, &rewritten);
            (false, Some(rewritten), any_origin)
        };

        if !blocked {
            for rule in self.stage(Stage::Transform) {
                if !rule.exception
                    && rule.matches(&ctx)
                    && let ModifierKind::Transform(transform) = &rule.kind
                    && let Some(rewritten) = transform.apply(url).filter(|u| is_web_url(u))
                {
                    return finish_rewrite(rewritten);
                }
            }
            if url.contains('?') || rewrite.is_some() {
                let rules = self.stage(Stage::RemoveParam);
                let excepted: Vec<&str> = rules
                    .iter()
                    .filter(|r| r.exception && r.matches(&ctx))
                    .filter_map(|r| match &r.kind {
                        ModifierKind::RemoveParam { key, .. } => Some(key.as_str()),
                        _ => None,
                    })
                    .collect();
                if !excepted.contains(&"") {
                    let mut next = rewrite.clone();
                    for rule in rules {
                        if !rule.exception
                            && rule.matches(&ctx)
                            && let ModifierKind::RemoveParam { prune, key } = &rule.kind
                            && !excepted.contains(&key.as_str())
                            && let Some(rewritten) = prune.apply(next.as_deref().unwrap_or(url))
                        {
                            next = Some(rewritten);
                        }
                    }
                    if let Some(rewritten) = next {
                        return finish_rewrite(rewritten);
                    }
                }
            }
        }

        if matches!(
            kind,
            "document" | "subdocument" | "image" | "media" | "object" | "other"
        ) {
            let skips = self.stage(Stage::UrlSkip);
            for rule in skips {
                let ModifierKind::UrlSkip {
                    skip: Some(skip),
                    key,
                } = &rule.kind
                else {
                    continue;
                };
                if rule.exception || (blocked && !skip.allow_blocked) || !rule.matches(&ctx) {
                    continue;
                }
                let excepted = !rule.important
                    && skips.iter().any(|exc| {
                        exc.exception
                            && matches!(&exc.kind, ModifierKind::UrlSkip { key: ek, .. } if ek.is_empty() || ek == key)
                            && exc.matches(&ctx)
                    });
                if !excepted && let Some(skipped) = skip.apply(url) {
                    return finish_rewrite(skipped);
                }
            }
        }

        let (mut strict_blocked, mut strict_excepted) = (false, false);
        for rule in self.stage(Stage::Block) {
            if rule.matches(&ctx) {
                if rule.exception {
                    strict_excepted = true;
                } else {
                    strict_blocked = true;
                }
            }
        }
        if strict_excepted {
            blocked = false;
        } else if strict_blocked {
            blocked = true;
        }
        (blocked, rewrite, false)
    }

    pub fn response(
        &self,
        url: &str,
        source: &str,
        kind: &str,
        method: &str,
        ip: Option<&str>,
        headers: &[(String, String)],
    ) -> ResponseMatch {
        let mut matched = ResponseMatch::default();
        if !self.has_response_rules() {
            return matched;
        }
        let ctx = ReqCtx::new(url, source, kind, method);
        let (mut removed, mut header_exceptions, mut all_excepted) =
            (Vec::new(), Vec::new(), false);
        for rule in &self.spec.response_headers {
            if !domain_list_matches(&rule.domains, &ctx.request_host) {
                continue;
            }
            if rule.exception {
                all_excepted |= rule.names.is_empty();
                header_exceptions.extend(rule.names.iter().cloned());
            } else {
                removed.extend(rule.names.iter().cloned());
            }
        }
        if !all_excepted {
            removed.retain(|name| !name.is_empty() && !header_exceptions.contains(name));
            removed.sort();
            removed.dedup();
            matched.removed_headers = removed;
        }

        let (mut permissions, mut stand_in) = (Vec::new(), None);
        let (mut hdr_blk, mut hdr_exc, mut ip_blk, mut ip_exc) = (false, false, false, false);
        for rule in self.stage(Stage::Response) {
            if !rule.matches(&ctx) {
                continue;
            }
            match &rule.kind {
                ModifierKind::Permissions(value) if !rule.exception => {
                    permissions.push(value.clone());
                }
                ModifierKind::Response {
                    header,
                    ip: ip_check,
                    stand_in: rule_stand_in,
                } => {
                    if !header.as_ref().is_none_or(|c| c.matches(headers))
                        || !ip_check
                            .as_ref()
                            .is_none_or(|c| ip.is_some_and(|addr| c.matches(addr)))
                    {
                        continue;
                    }
                    if !rule.exception && rule_stand_in.is_some() {
                        stand_in = rule_stand_in.clone();
                    }
                    if header.is_some() {
                        if rule.exception {
                            hdr_exc = true;
                        } else {
                            hdr_blk = true;
                        }
                    }
                    if ip_check.is_some() {
                        if rule.exception {
                            ip_exc = true;
                        } else {
                            ip_blk = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if ((hdr_blk && !hdr_exc) || (ip_blk && !ip_exc))
            && !self.is_plain_excepted(ctx.request.as_ref())
        {
            matched.blocked = true;
            matched.stand_in = stand_in;
        }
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
        let (before_q, after_q) = url.split_once('?')?;
        let (query, fragment) = after_q
            .find('#')
            .map_or((after_q, ""), |at| after_q.split_at(at));
        if query.is_empty() {
            return None;
        }
        let mut kept = Vec::new();
        let mut removed = false;
        for part in query.split('&') {
            let (key, raw_value) = part.split_once('=').unwrap_or((part, ""));
            if self.matches(key, raw_value) {
                removed = true;
            } else if raw_value.is_empty() {
                kept.push(key.to_owned());
            } else {
                kept.push(format!("{key}={raw_value}"));
            }
        }
        if !removed {
            return None;
        }
        let mut out = before_q.to_owned();
        if !kept.is_empty() {
            out.push('?');
            out.push_str(&kept.join("&"));
        }
        out.push_str(fragment);
        Some(out)
    }
}

fn parse_rule(spec: &RuleSpec) -> Option<Rule> {
    let line = spec.line.trim();
    let (exception, body) = match line.strip_prefix("@@") {
        Some(body) => (true, body),
        None => (false, line),
    };
    let (pattern, options) = split_rule(body)?;
    let mut kept = Vec::new();
    let (mut types, mut saw_type) = (ALL_TYPES, false);
    let (mut strict_party, mut important, mut other_action) = (None, false, false);
    let (mut modifiers, mut conditions) = (0u8, 0u8);
    let (mut modifier_kind, mut header, mut ip, mut request_header, mut stand_in) =
        (None, None, None, None, None);
    let mut cname = false;

    for option in options {
        let (negated, bare) = strip_negation(option);
        let (name, value) = bare.split_once('=').unwrap_or((bare, ""));
        let name = name.trim();
        if let Some(action) = Action::of(name) {
            match action {
                Action::Cname => {
                    if !exception {
                        return None;
                    }
                    cname = true;
                }
                Action::RequestHeader => {
                    conditions += 1;
                    request_header = Some(HeaderCheck::parse(value)?);
                }
                Action::UrlSkip => {
                    if !spec.trusted {
                        return None;
                    }
                    modifiers += 1;
                    let skip = if exception {
                        None
                    } else {
                        Some(UrlSkip::parse(value)?)
                    };
                    modifier_kind = Some(ModifierKind::UrlSkip {
                        skip,
                        key: value.trim().to_owned(),
                    });
                }
                Action::UriTransform => {
                    if !spec.trusted {
                        return None;
                    }
                    modifiers += 1;
                    modifier_kind = Some(ModifierKind::Transform(RegexReplace::parse(
                        value,
                        Some(pattern),
                    )?));
                }
                Action::RemoveParam => {
                    modifiers += 1;
                    modifier_kind = Some(ModifierKind::RemoveParam {
                        prune: Prune::parse(value)?,
                        key: value.trim().to_owned(),
                    });
                }
                Action::Header => {
                    conditions += 1;
                    header = Some(HeaderCheck::parse(value)?);
                }
                Action::IpAddress => {
                    conditions += 1;
                    ip = Some(IpCheck::parse(value)?);
                }
                Action::Permissions => {
                    modifiers += 1;
                    modifier_kind = Some(ModifierKind::Permissions(value.replace('|', ", ")));
                }
                Action::Replace => {
                    modifiers += 1;
                    let replace = if exception {
                        None
                    } else {
                        Some(RegexReplace::parse(value, None)?)
                    };
                    modifier_kind = Some(ModifierKind::Replace {
                        replace,
                        key: value.trim().to_owned(),
                    });
                }
                Action::StrictParty => {
                    strict_party = Some(matches!(name, "strict1p" | "strict-first-party"));
                }
            }
            continue;
        }
        important |= name == "important";
        if name == "all" {
            saw_type = true;
            types = ALL_TYPES;
            continue;
        }
        if is_type_option(name) {
            saw_type = true;
            let bit = type_bit(name);
            if negated {
                types &= !bit;
            } else {
                if types == ALL_TYPES {
                    types = 0;
                }
                types |= bit;
            }
            kept.push(option);
            continue;
        }
        if matches!(name, "redirect" | "redirect-rule") && !value.is_empty() {
            stand_in = Some((option, value.split(':').next().unwrap_or(value).to_owned()));
            continue;
        }
        other_action |= name == "csp";
        kept.push(option);
    }

    if (ip.is_none() || header.is_some())
        && let Some((option, _)) = stand_in.take()
    {
        kept.push(option);
        other_action = true;
    }
    if modifiers > 1
        || (modifiers > 0 && other_action)
        || (conditions > 0 && (modifiers > 0 || other_action))
        || (request_header.is_some() && conditions > 1)
    {
        return None;
    }
    if strict_party.is_some() {
        kept.retain(|opt| {
            !matches!(
                opt.trim_start_matches('~'),
                "1p" | "3p" | "first-party" | "third-party" | "strict1p" | "strict3p"
            )
        });
    }
    let kind = if let Some(kind) = modifier_kind {
        kind
    } else if let Some(check) = request_header {
        ModifierKind::RequestHeader(check)
    } else if header.is_some() || ip.is_some() {
        ModifierKind::Response {
            header,
            ip,
            stand_in: stand_in.map(|(_, name)| name),
        }
    } else if cname {
        ModifierKind::Cname
    } else if strict_party.is_some() {
        ModifierKind::Block
    } else {
        return None;
    };
    let is_permissions = matches!(kind, ModifierKind::Permissions(_));
    if !saw_type && is_permissions {
        types = TYPE_DOCUMENT | TYPE_SUBDOCUMENT;
    }
    let matcher = if matches!(pattern, "" | "*") && kept.is_empty() && !is_permissions {
        RuleMatcher::All
    } else {
        RuleMatcher::Engine(Box::new(Mutex::new(build_engine(
            pattern,
            &kept,
            is_permissions,
        )?)))
    };
    Some(Rule {
        matcher,
        exception,
        important,
        types,
        prefilter: Prefilter::of(pattern),
        strict_party,
        kind,
    })
}

fn build_exceptions(lines: &[String]) -> Engine {
    let mut list = String::with_capacity(lines.len() * 32);
    for line in lines {
        let Some(body) = line.trim().strip_prefix("@@") else {
            continue;
        };
        match split_rule(body) {
            None => {
                list.push_str(body);
                list.push_str("$all\n");
            }
            Some((pattern, options)) => {
                list.push_str(pattern);
                list.push('$');
                list.push_str(&options.join(","));
                if !options.iter().any(|opt| is_type_option(opt)) {
                    list.push_str(",all");
                }
                list.push('\n');
            }
        }
    }
    engine_from_rules(list)
}

fn build_engine(pattern: &str, kept: &[&str], permissions: bool) -> Option<Engine> {
    let mut options: Vec<&str> = kept.to_vec();
    if !options
        .iter()
        .any(|opt| is_type_option(opt.trim_start_matches('~')))
    {
        if permissions {
            options.extend(["doc", "frame"]);
        } else {
            options.push("all");
        }
    }
    let mut rule = if pattern.is_empty() { "*" } else { pattern }.to_owned();
    if !options.is_empty() {
        rule.push('$');
        rule.push_str(&options.join(","));
    }
    Some(engine_from_rules(rule))
}

fn strip_negation(text: &str) -> (bool, &str) {
    text.strip_prefix('~').map_or((false, text), |r| (true, r))
}

fn until(text: &str, delimiter: char) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == delimiter {
            return Some((&text[..at], &text[at + 1..]));
        }
    }
    None
}

pub(crate) fn delimited(text: &str, delimiter: char) -> Option<(&str, &str)> {
    until(text.strip_prefix(delimiter)?, delimiter)
}

/// Regex compiled with `regex` first, falling back to `fancy-regex`, then `regress` for JS syntax.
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
            .filter_map(|(on, f)| on.then_some(f))
            .collect();
        let fancy_src = if inline.is_empty() {
            pattern.clone()
        } else {
            format!("(?{inline}){pattern}")
        };
        if let Ok(re) = fancy_regex::Regex::new(&fancy_src) {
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

    fn capture(&self, text: &str) -> Option<String> {
        match self {
            Self::Fast(re) => re.captures(text)?.get(1).map(|c| c.as_str().to_owned()),
            Self::Fancy(re) => re
                .captures(text)
                .ok()
                .flatten()?
                .get(1)
                .map(|c| c.as_str().to_owned()),
            Self::Regress(re) => text.get(re.find(text)?.group(1)?).map(str::to_owned),
        }
    }

    fn replace(&self, text: &str, template: &Template, all: bool) -> Option<String> {
        let limit = usize::from(!all);
        let replaced = match self {
            Self::Fast(re) => re
                .replacen(text, limit, |c: &regex::Captures<'_>| {
                    template.expand(
                        text,
                        c.get_match().range(),
                        c.len() - 1,
                        |i| Some(c.get(i)?.range()),
                        |n| Some(c.name(n)?.range()),
                    )
                })
                .into_owned(),
            Self::Fancy(re) => re
                .try_replacen(text, limit, |c: &fancy_regex::Captures<'_, str>| {
                    template.expand(
                        text,
                        c.get(0).map_or(0..0, |m| m.range()),
                        c.len() - 1,
                        |i| Some(c.get(i)?.range()),
                        |n| Some(c.name(n)?.range()),
                    )
                })
                .ok()?
                .into_owned(),
            Self::Regress(re) => {
                let mut out = String::with_capacity(text.len());
                let mut last = 0;
                for m in re.find_iter(text).take(if all { usize::MAX } else { 1 }) {
                    out.push_str(&text[last..m.start()]);
                    out.push_str(&template.expand(
                        text,
                        m.range(),
                        m.captures.len(),
                        |i| m.group(i),
                        |n| m.named_group(n),
                    ));
                    last = m.end();
                }
                out.push_str(&text[last..]);
                out
            }
        };
        (replaced != text).then_some(replaced)
    }
}

/// JavaScript `String.replace` template, expanded uniformly across all three regex engines.
struct Template(Vec<Part>);

enum Part {
    Text(String),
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
            let (part, used) = match (chars.next(), chars.next()) {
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
                (Some(d), next) if d.is_ascii_digit() => {
                    let ones = next.and_then(|c| c.to_digit(10)).map(|n| n as usize);
                    (
                        Some(Part::Group((d as u8 - b'0') as usize, ones)),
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
        let slice = |r: Option<std::ops::Range<usize>>| r.and_then(|r| text.get(r)).unwrap_or("");
        let mut out = String::new();
        for part in &self.0 {
            match part {
                Part::Text(lit) => out.push_str(lit),
                Part::Whole => out.push_str(slice(Some(whole.clone()))),
                Part::Before => out.push_str(&text[..whole.start]),
                Part::After => out.push_str(&text[whole.end..]),
                Part::Named(name) => out.push_str(slice(named(name))),
                Part::Group(first, second) => {
                    let in_range = |i: &usize| (1..=groups).contains(i);
                    if let Some(at) = second.map(|s| first * 10 + s).filter(in_range) {
                        out.push_str(slice(group(at)));
                        continue;
                    }
                    if in_range(first) {
                        out.push_str(slice(group(*first)));
                    } else {
                        out.push_str(&format!("${first}"));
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

fn compile_glob(value: &str, qmark: &str, anchored: bool) -> Option<Pattern> {
    let mut pattern = String::with_capacity(value.len() * 2 + 2);
    if anchored {
        pattern.push('^');
    }
    for c in value.chars() {
        match c {
            '*' => pattern.push_str(".*"),
            '?' => pattern.push_str(qmark),
            c => pattern.push_str(&regex::escape(&c.to_string())),
        }
    }
    if anchored {
        pattern.push('$');
    }
    Pattern::new(&pattern, "i")
}

fn replacements(value: &str) -> String {
    value
        .replace("\\/", "/")
        .replace("\\,", ",")
        .replace("\\$", "$")
}

fn parse_url_lenient(text: &str) -> Option<Url> {
    Url::parse(text)
        .or_else(|_| {
            Url::parse(&format!(
                "https://x.invalid/{}",
                text.trim_start_matches('/')
            ))
        })
        .ok()
}

fn decode_base64(value: &str, safe: bool) -> Option<String> {
    let clean: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    let bytes = if safe {
        URL_SAFE_NO_PAD.decode(&clean)
    } else {
        STANDARD_NO_PAD.decode(&clean)
    }
    .ok()?;
    String::from_utf8(bytes).ok()
}

fn has_other_scheme(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !scheme.eq_ignore_ascii_case("http")
            && !scheme.eq_ignore_ascii_case("https")
    })
}

fn is_web_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
}

fn same_origin(a: &str, b: &str) -> bool {
    Url::parse(a).ok().map(|u| u.origin()) == Url::parse(b).ok().map(|u| u.origin())
}

/// The lowercased host of a URL or origin (`""` when it has none).
pub fn host_of(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    Url::parse(trimmed)
        .or_else(|_| Url::parse(&format!("http://{trimmed}")))
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase())
        })
        .unwrap_or_default()
}

pub(crate) fn split_html_rule(line: &str) -> Option<(bool, &str, &str)> {
    line.split_once("#@#^")
        .map(|(d, r)| (true, d, r))
        .or_else(|| line.split_once("##^").map(|(d, r)| (false, d, r)))
}

pub(crate) fn parse_domains(domains: &str) -> Vec<String> {
    domains
        .split(',')
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect()
}

fn response_header_rule(line: &str) -> Option<ResponseHeaderSpec> {
    const REMOVABLE: [&str; 4] = ["location", "refresh", "report-to", "set-cookie"];
    let (exception, domains, body) = split_html_rule(line)?;
    let names: Vec<String> = body
        .strip_prefix("responseheader(")?
        .strip_suffix(')')?
        .split(',')
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| REMOVABLE.contains(&n.as_str()))
        .collect();
    if names.is_empty() || (!exception && domains.is_empty()) {
        return None;
    }
    Some(ResponseHeaderSpec {
        domains: parse_domains(domains),
        names,
        exception,
    })
}

pub(crate) fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

pub(crate) fn domain_list_matches(domains: &[String], host: &str) -> bool {
    let (mut positive, mut matched) = (false, false);
    for domain in domains {
        let (negated, domain) = strip_negation(domain);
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
        return entity_stem(host).is_some_and(|stem| host_matches(stem, entity));
    }
    if domain.contains(['*', '?']) {
        return compile_glob(domain, ".", true).is_some_and(|re| re.is_match(host));
    }
    host_matches(host, domain)
}

/// A hostname less its public suffix (`www.example` for `www.example.co.uk`).
pub(crate) fn entity_stem(host: &str) -> Option<&str> {
    let suffix = psl::suffix_str(host)?;
    host.strip_suffix(suffix)?.strip_suffix('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modifiers(lines: &str) -> Modifiers {
        Modifiers::new(extract(lines, true).spec)
    }

    fn request(blocker: &Modifiers, url: &str, kind: &str) -> (bool, Option<String>, bool) {
        blocker.request(url, "https://site.example/", kind, "GET", false, None)
    }

    #[test]
    fn unconstrained_matcher_preserves_engine_type_method_and_scheme_gates() {
        let engine = build_engine("*", &[], false).unwrap();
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
                .response(
                    "https://cdn.shop.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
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
                "https://track.example/?url=https%3A%2F%2Fnews.example%2F",
                "https://site.example/",
                "document",
                "GET",
                false,
                None
            ),
            (false, None, false)
        );
        let blocked = modifiers("||track.example^$doc,urlskip=?url -blocked\n");
        let (blocked, rewrite, any_origin) = blocked.request(
            "https://track.example/?url=https%3A%2F%2Fnews.example%2F",
            "https://track.example/",
            "document",
            "GET",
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
        let response = rules.response(
            "https://cdn.example/script.js",
            "https://site.example/",
            "script",
            "GET",
            None,
            &headers,
        );
        assert!(response.blocked);
        let response = rules.response(
            "https://cdn.example/script.js",
            "https://site.example/",
            "script",
            "GET",
            None,
            &[("Server".to_owned(), "nginx".to_owned())],
        );
        assert!(!response.blocked);
        let response = rules.response(
            "https://bad.example/",
            "https://bad.example/",
            "document",
            "GET",
            Some("185.100.85.248"),
            &[],
        );
        assert!(response.blocked);
        let response = rules.response(
            "https://ok.example/",
            "https://ok.example/",
            "document",
            "GET",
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
        let response = rules.response(
            "https://stream.example/",
            "https://stream.example/",
            "document",
            "GET",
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
        assert!(
            !rules
                .response(
                    "https://cdn.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    None,
                    &headers,
                )
                .blocked
        );
        let allowed = rules.response(
            "https://cdn.example/a.js",
            "https://site.example/",
            "script",
            "GET",
            None,
            &headers,
        );
        assert!(!allowed.blocked);
        let page = rules.response(
            "https://page.example/",
            "https://page.example/",
            "document",
            "GET",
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
                .response(
                    "https://cdn.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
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
        let headers = vec![
            ("Via".to_owned(), "cache, Google".to_owned()),
            ("Via".to_owned(), "nginx".to_owned()),
        ];
        assert!(
            rules
                .response(
                    "https://cdn.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    None,
                    &headers,
                )
                .blocked
        );
        // uBO only reads the first header of that name, even when a later one would match.
        assert!(
            !rules
                .response(
                    "https://later.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    None,
                    &headers,
                )
                .blocked
        );
        let headers = vec![("Server".to_owned(), "nginx".to_owned())];
        assert!(
            !rules
                .response(
                    "https://both.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    Some("5.6.7.8"),
                    &headers,
                )
                .blocked
        );
        assert!(
            rules
                .response(
                    "https://both.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    Some("1.2.3.4"),
                    &headers,
                )
                .blocked
        );
        assert!(
            rules
                .response(
                    "https://prefix.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    Some("10.0.0.7"),
                    &[],
                )
                .blocked
        );
        assert!(
            !rules
                .response(
                    "https://prefix.example/a.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    Some("110.0.0.7"),
                    &[],
                )
                .blocked
        );
    }

    #[test]
    fn drops_rules_whose_conditions_u_bo_cannot_evaluate() {
        // A response condition and a request-time modifier never meet in uBO, so it keeps neither.
        let spec = extract(
            "||mix.example^$doc,removeparam=x,header=server:nginx\n\
             ||redir.example^$script,redirect=noopjs,header=server:nginx\n",
            true,
        )
        .spec;
        assert!(Modifiers::new(spec).is_empty());
        // An untrusted uritransform is rejected as a whole, not applied.
        let spec = extract("||shop.example/ref$doc,uritransform=/ref/x/\n", false).spec;
        assert!(Modifiers::new(spec).is_empty());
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
                "https://api.example/y",
                "https://www.api.example/",
                "script",
                "GET",
                false,
                None
            ),
            (true, None, false)
        );
        let wildcard = modifiers("*$strict3p,ipaddress=0.0.0.0,domain=~0.0.0.0\n");
        assert_eq!(
            wildcard.request(
                "https://site.example/",
                "https://site.example/",
                "document",
                "GET",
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
    fn replaces_text_in_a_response_body() {
        let rules = modifiers("||site.example^$replace=/openNewTab\\(\".*?\"\\)/null/g\n");
        assert!(rules.has_body_rules());
        assert!(rules.body_filter_applies(
            "https://site.example/app.js",
            "https://site.example/",
            "script",
            "GET",
            200,
            "application/javascript",
            "",
        ));
        assert!(!rules.body_filter_applies(
            "https://other.example/app.js",
            "https://other.example/",
            "script",
            "GET",
            200,
            "application/javascript",
            "",
        ));
        let body = b"openNewTab(\"a\");openNewTab(\"b\");";
        assert_eq!(
            rules
                .filter_body(
                    "https://site.example/app.js",
                    "https://site.example/",
                    "script",
                    "GET",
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
            "https://site.example/",
            "https://site.example/",
            "document",
            "GET",
            200,
            "text/html; charset=utf-8",
            "",
        ));
        assert!(!rules.body_filter_applies(
            "https://site.example/",
            "https://site.example/",
            "image",
            "GET",
            200,
            "text/html",
            "",
        ));
        let body = b"<html><head><script>var adserverDomain = 1;</script>\
                     <script data-cfasync>x()</script><script>keep()</script></head></html>";
        let filtered = rules
            .filter_body(
                "https://site.example/",
                "https://site.example/",
                "document",
                "GET",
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
                "https://site.example/",
                "https://site.example/",
                "document",
                method,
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
                    "https://site.example/",
                    "https://site.example/",
                    "document",
                    "GET",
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
                    &url,
                    &url,
                    "xmlhttprequest",
                    "GET",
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
                .filter_body(url, url, "xmlhttprequest", "GET", "text/plain", body)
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
                url,
                "https://site.example/",
                "script",
                "GET",
                &[("Cookie".to_owned(), cookie.to_owned())],
            )
        };
        assert_eq!(
            rules.request_header_names(
                "https://a.workers.dev/index.js",
                "https://site.example/",
                "script",
                "GET"
            ),
            ["cookie"]
        );
        assert!(
            rules
                .request_header_names(
                    "https://a.workers.dev/other.js",
                    "https://site.example/",
                    "script",
                    "GET"
                )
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
            rules.response(
                "https://site.example/a.js",
                "https://site.example/",
                "script",
                "GET",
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
}
