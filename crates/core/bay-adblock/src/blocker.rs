use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use adblock::Engine;
use adblock::engine::{SERIALIZED_HEADER_LENGTH, SharedBytes};
use adblock::lists::{FilterFormat, FilterSet, ParseOptions, RuleTypes};
use adblock::request::Request;
use adblock::resources::{InMemoryResourceStorage, PermissionMask, ResourceType};
use serde::Serialize;

use crate::modifiers::{BayFilterRequest, Modifiers, ResponseMatch, Spec};

mod cosmetics;

/// A network and cosmetic filter engine built from filter list text. Safe to share between threads.
pub struct Blocker {
    // RwLock allows concurrent read-only network/cosmetic lookups across all IO/network/renderer threads;
    // only `use_resources` takes a write lock on initialization/reload.
    engine: RwLock<Engine>,
    generic_sheet: OnceLock<cosmetics::GenericSheet>,
    /// Selected security lists' network rules, isolated from ordinary exceptions and pauses.
    security: Option<Engine>,
    /// The lists' `$popup` rules as `$document` rules (crate::adapt), asked about pages a page opens.
    popups: Engine,
    /// The rules adblock-rust can't represent (crate::modifiers): URL skips, response headers, addresses, permissions.
    pub(crate) modifiers: Modifiers,
    /// Data URLs of the resources response rules answer with, which the engine's storage doesn't hand out.
    stand_ins: RwLock<HashMap<String, String>>,
}

/// [`Blocker::serialize`]'s format: this tag, five lengths (u64, little-endian: main engine, popup engine,
/// plain-exceptions engine, optional security engine, modifier spec JSON), then those pieces, each engine after the zero bytes of
/// [`engine_padding`]. Earlier formats (`BAY8` and older) are rebuilt.
const SERIALIZED_TAG: &[u8; 4] = b"BAY9";

/// How many zero bytes put an engine written at `offset` where its rules start on an 8-byte boundary, for
/// `Engine::deserialize_shared` to read them in place.
fn engine_padding(offset: usize) -> usize {
    offset.wrapping_add(SERIALIZED_HEADER_LENGTH).wrapping_neg() % 8
}

/// One filter list for [`Blocker::from_lists`]: its text, in Adblock Plus syntax or as a hosts file.
pub struct FilterList<'a> {
    pub text: &'a str,
    pub hosts: bool,
    /// Keep blocking network requests from this list when ordinary filtering is paused.
    pub security: bool,
    /// Permission bit 1 allows uBO's trusted scriptlets; grant only to Bay's uAssets catalogue entries.
    pub permissions: u8,
}

/// How many rules of each kind a list gave the engine, in [`Blocker::from_lists`] order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCounts {
    pub network_filters: u32,
    pub cosmetic_filters: u32,
}

/// What a page needs from the cosmetic filters, with its scriptlets ([`Blocker::page_resources`]).
#[derive(Serialize)]
pub struct PageResources {
    pub hide: Vec<String>,
    pub exceptions: Vec<String>,
    pub generichide: bool,
    /// Scriptlet code to run in the page's main world; empty without resources ([`Blocker::use_resources`]).
    pub script: String,
    /// Parsed procedural/action filters for the page's content script.
    pub procedural: Vec<serde_json::Value>,
}

#[derive(Default)]
pub struct RequestMatch {
    pub blocked: bool,
    /// A replacement resource as a data URL. Applies only when `blocked` is true.
    pub redirect: Option<String>,
    /// The URL to load instead, without the parameters `$removeparam` rules strip. Only when `blocked` is false.
    pub rewrite: Option<String>,
    /// Whether the rewrite may load from another origin (`$urlskip`), rather than the request's own.
    pub rewrite_any_origin: bool,
}

impl Blocker {
    /// Builds an engine from one or more filter lists joined into one text. Only uBO's own lists are trusted with
    /// `$urlskip`; use [`Blocker::from_lists`] to mark them.
    pub fn new(lists: &str) -> Self {
        let extracted = crate::modifiers::extract(lists, false);
        let adapted = crate::adapt::adapt(&extracted.list);
        let mut set = FilterSet::new(false);
        set.add_filter_list(adapted.main, ParseOptions::default());
        Self::from_engines(
            Engine::new_with_filter_set(set),
            plain_engine(&adapted.popups),
            None,
            Modifiers::new(extracted.spec),
        )
    }

    /// Builds an engine from separate lists, so each list's rule count can be read back ([`Blocker::list_counts`]).
    /// uBO's `!#if` blocks are resolved as uBO resolves them on Chromium.
    pub fn from_lists(lists: &[FilterList]) -> Self {
        Self::from_lists_for(lists, crate::Platform::DesktopChromium)
    }

    /// [`Blocker::from_lists`], resolving uBO's `!#if` blocks for `platform` (the mobile engines pass theirs).
    pub fn from_lists_for(lists: &[FilterList], platform: crate::Platform) -> Self {
        let mut set = FilterSet::new(false);
        let mut security = lists
            .iter()
            .any(|l| l.security)
            .then(|| FilterSet::new(false));
        let mut popups = String::new();
        let mut spec = Spec::default();
        for list in lists {
            let (format, text) = if list.hosts {
                (FilterFormat::Hosts, list.text.to_owned())
            } else {
                let text = crate::preprocess::preprocess_for(list.text, platform);
                let extracted = crate::modifiers::extract(&text, list.permissions & 1 != 0);
                spec.merge(extracted.spec);
                let adapted = crate::adapt::adapt(&extracted.list);
                popups.push_str(&adapted.popups);
                (
                    FilterFormat::Standard,
                    crate::adapt::block_documents_of_hostname_rules(&adapted.main),
                )
            };
            let options = ParseOptions {
                format,
                permissions: PermissionMask::from_bits(list.permissions),
                ..ParseOptions::default()
            };
            // Preserve the same source indices for per-list counts in both engines.
            // Keep cosmetic rules in the ordinary engine, including badware's selectors.
            if let Some(security) = &mut security {
                if list.security {
                    let cosmetic = text
                        .split_inclusive('\n')
                        .filter(|line| line.contains('#'))
                        .collect();
                    set.add_filter_list(
                        cosmetic,
                        ParseOptions {
                            rule_types: RuleTypes::CosmeticOnly,
                            ..options
                        },
                    );
                    security.add_filter_list(
                        text,
                        ParseOptions {
                            rule_types: RuleTypes::NetworkOnly,
                            ..options
                        },
                    );
                    continue;
                }
                security.add_filter_list(String::new(), options);
            }
            set.add_filter_list(text, options);
        }
        Self::from_engines(
            Engine::new_with_filter_set(set),
            plain_engine(&popups),
            security.map(Engine::new_with_filter_set),
            Modifiers::new(spec),
        )
    }

    fn from_engines(
        engine: Engine,
        popups: Engine,
        security: Option<Engine>,
        modifiers: Modifiers,
    ) -> Self {
        Self {
            engine: RwLock::new(engine),
            generic_sheet: OnceLock::new(),
            security,
            popups,
            modifiers,
            stand_ins: RwLock::new(HashMap::new()),
        }
    }

    fn engine(&self) -> RwLockReadGuard<'_, Engine> {
        read_lock(&self.engine)
    }

    /// The engine in adblock-rust's binary format, to cache and load with [`Blocker::deserialize`].
    pub fn serialize(&self) -> Vec<u8> {
        let main = self.engine().serialize();
        let popups = self.popups.serialize();
        let exceptions = self.modifiers.serialize_exceptions();
        let security = self
            .security
            .as_ref()
            .map(Engine::serialize)
            .unwrap_or_default();
        let spec = self.modifiers.serialize_spec();
        // At most 7 bytes of padding before each engine.
        let mut data = Vec::with_capacity(
            SERIALIZED_TAG.len()
                + 40
                + 4 * 7
                + security.len()
                + main.len()
                + popups.len()
                + exceptions.len()
                + spec.len(),
        );
        data.extend_from_slice(SERIALIZED_TAG);
        for length in [
            main.len(),
            popups.len(),
            exceptions.len(),
            security.len(),
            spec.len(),
        ] {
            data.extend_from_slice(&(length as u64).to_le_bytes());
        }
        for engine in [&main, &popups, &exceptions, &security] {
            data.resize(data.len() + engine_padding(data.len()), 0);
            data.extend_from_slice(engine);
        }
        data.extend_from_slice(&spec);
        data
    }

    /// An engine [`Blocker::serialize`] wrote, or `None` when the data is damaged or from another adblock-rust. It keeps
    /// `file` and reads its rules from there instead of copying them.
    pub fn deserialize(file: SharedBytes) -> Option<Self> {
        let data: &[u8] = (*file).as_ref();
        let rest = data.strip_prefix(SERIALIZED_TAG)?;
        let (main_length, rest) = rest.split_first_chunk::<8>()?;
        let (popup_length, rest) = rest.split_first_chunk::<8>()?;
        let (exceptions_length, rest) = rest.split_first_chunk::<8>()?;
        let (security_length, rest) = rest.split_first_chunk::<8>()?;
        let (spec_length, _) = rest.split_first_chunk::<8>()?;
        let section = |start: usize, length: &[u8; 8]| {
            let length = usize::try_from(u64::from_le_bytes(*length)).ok()?;
            Some(start..start.checked_add(length)?)
        };

        let header = SERIALIZED_TAG.len() + 40;
        let main = section(header + engine_padding(header), main_length)?;
        let popups = section(
            main.end.checked_add(engine_padding(main.end))?,
            popup_length,
        )?;
        let exceptions = section(
            popups.end.checked_add(engine_padding(popups.end))?,
            exceptions_length,
        )?;
        let security = section(
            exceptions.end.checked_add(engine_padding(exceptions.end))?,
            security_length,
        )?;
        let spec = data.get(section(security.end, spec_length)?)?;
        let read = |range| {
            let mut engine = Engine::default();
            engine
                .deserialize_shared(file.clone(), range)
                .ok()
                .map(|()| engine)
        };
        Some(Self::from_engines(
            read(main)?,
            read(popups)?,
            if security.is_empty() {
                None
            } else {
                Some(read(security)?)
            },
            Modifiers::with_exceptions(serde_json::from_slice(spec).ok()?, read(exceptions)?),
        ))
    }

    /// Each list's rule counts, in the order the lists were given (kept through serialization).
    pub fn list_counts(&self) -> Vec<ListCounts> {
        let mut counts: Vec<_> = self
            .engine()
            .get_debug_info()
            .source_info
            .iter()
            .map(|source| ListCounts {
                network_filters: source.network_filter_count,
                cosmetic_filters: source.cosmetic_filter_count,
            })
            .collect();
        if let Some(security) = &self.security {
            for (count, source) in counts.iter_mut().zip(security.get_debug_info().source_info) {
                count.network_filters += source.network_filter_count;
            }
        }
        counts
    }

    /// Redirect and scriptlet resources, as adblock-rust's `Resource` JSON array. False when it can't be read.
    pub fn use_resources(&self, json: &str) -> bool {
        let Ok(resources) = serde_json::from_str::<Vec<adblock::resources::Resource>>(json) else {
            return false;
        };
        // Engine::use_resources silently ignores bad entries; reject the bundle whole instead.
        let mut storage = InMemoryResourceStorage::default();
        let wanted: HashSet<&str> = self.modifiers.stand_ins().collect();
        let mut stand_ins = HashMap::new();
        for resource in resources {
            for name in std::iter::once(&resource.name).chain(&resource.aliases) {
                if let (true, ResourceType::Mime(mime)) =
                    (wanted.contains(name.as_str()), &resource.kind)
                {
                    let mime: &str = mime.into();
                    let url = format!("data:{mime};base64,{}", resource.content);
                    stand_ins.insert(name.clone(), url);
                }
            }
            if storage.add_resource(resource).is_err() {
                return false;
            }
        }
        write_lock(&self.engine).use_resource_storage(storage);
        *write_lock(&self.stand_ins) = stand_ins;
        true
    }

    /// The page's cosmetic resources, its scriptlets included.
    pub fn page_resources(&self, url: &str) -> PageResources {
        let resources = self.engine().url_cosmetic_resources(url);
        let mut hide: Vec<String> = resources.hide_selectors.into_iter().collect();
        hide.sort();
        let mut exceptions: Vec<String> = resources.exceptions.into_iter().collect();
        exceptions.extend(self.modifiers.cosmetic_exceptions().iter().cloned());
        exceptions.sort();
        exceptions.dedup();
        let script = scriptlet_source(resources.injected_script);
        PageResources {
            hide,
            exceptions,
            generichide: resources.generichide,
            script,
            procedural: cosmetics::procedural_rules(resources.procedural_actions),
        }
    }

    /// Add this engine to a 32 KiB Bloom filter shared by all renderers. Each
    /// 16-bit part of a SeaHash selects one bit in its own 8 KiB partition.
    pub(crate) fn add_scriptlet_hosts(&self, bits: &mut [u8]) {
        for hash in self.engine().scriptlet_hashes() {
            for i in 0..4 {
                let bit = ((hash >> (16 * i)) & 0xffff) as usize;
                bits[i * 8192 + bit / 8] |= 1 << (bit % 8);
            }
        }
    }

    /// Only the page's scriptlet code ([`Blocker::page_resources`]'s `script`), for a document about to start.
    pub fn scriptlets(&self, url: &str) -> String {
        let script = self.engine().url_scriptlets(url);
        scriptlet_source(script)
    }

    /// What to do with a request (a mobile engine's question): let it load, block it, or answer it with a harmless
    /// stand-in (`$redirect`, as a `data:` URL), which keeps pages that expect an ad script from breaking.
    pub fn check(&self, url: &str, source_url: &str, kind: &str) -> Check {
        let result = self.match_request(url, source_url, kind, "GET");
        match (result.blocked, result.redirect) {
            (true, Some(redirect)) => Check::Redirect(redirect),
            (true, None) => Check::Block,
            _ => Check::Allow,
        }
    }

    /// Redirect and scriptlet resources from a file of adblock-rust `Resource` JSON (`resources/resources.json`).
    pub fn use_resources_file(&self, path: &std::path::Path) -> bool {
        std::fs::read_to_string(path).is_ok_and(|json| self.use_resources(&json))
    }

    /// Whether a request should be blocked. `kind` is a resource type such as `script`, `image` or `xhr`.
    pub fn should_block(&self, url: &str, source_url: &str, kind: &str, method: &str) -> bool {
        self.match_request(url, source_url, kind, method).blocked
    }

    /// The Content-Security-Policy `$csp` rules add to a document's response, if any. `kind` is `document` or
    /// `subdocument`.
    pub fn content_security_policy(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
    ) -> Option<String> {
        let request = Request::new(url, source_url, kind, "GET").ok()?;
        self.engine().get_csp_directives(&request)
    }

    pub(crate) fn csp_prepared(&self, hop: &BayFilterRequest) -> Option<String> {
        let request = hop.parsed()?;
        // The navigation CSP hook historically evaluates GET even on form submissions.
        use adblock::request::RequestMethod;
        if request.method == Some(RequestMethod::Get) {
            return self.engine().get_csp_directives(request);
        }
        let mut get = request.clone();
        get.method = Some(RequestMethod::Get);
        self.engine().get_csp_directives(&get)
    }

    /// Whether a page may not open `url` in a new tab or window: a `$popup` rule, or a rule that blocks it as a document
    /// (uBO would show its block page in the new tab). A `$popup` exception decides first. `source_url` is the opener.
    fn blocks_popup(&self, url: &str, source_url: &str, method: &str) -> bool {
        let Ok(request) = Request::new(url, source_url, "document", method) else {
            return false;
        };
        let popup = self.popups.check_network_request(&request);
        if popup.exception.is_some() {
            return false;
        }
        popup.should_block() || self.engine().check_network_request(&request).should_block()
    }

    pub fn match_request(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
    ) -> RequestMatch {
        if kind == "popup" {
            return RequestMatch {
                blocked: self.blocks_popup(url, source_url, method),
                ..RequestMatch::default()
            };
        }
        self.match_prepared(&BayFilterRequest::new(url, source_url, kind, method))
    }

    fn security_blocks_request(&self, request: &Request) -> bool {
        self.security
            .as_ref()
            .is_some_and(|engine| engine.check_network_request(request).should_block())
    }

    pub(crate) fn security_blocked(&self, hop: &BayFilterRequest) -> bool {
        self.security.is_some()
            && hop
                .parsed()
                .is_some_and(|request| self.security_blocks_request(request))
    }

    pub(crate) fn match_prepared(&self, hop: &BayFilterRequest) -> RequestMatch {
        let Some(request) = hop.parsed() else {
            return RequestMatch::default();
        };
        if self.security_blocks_request(request) {
            return RequestMatch {
                blocked: true,
                ..RequestMatch::default()
            };
        }
        let result = self.engine().check_network_request(request);
        let engine_blocked = result.should_block();
        // A redirect-rule without a matching block must not redirect an allowed request.
        let redirect = if engine_blocked {
            result.redirect
        } else {
            None
        };
        let (blocked, rewrite, rewrite_any_origin) =
            self.modifiers
                .request(hop, engine_blocked, result.rewritten_url);
        RequestMatch {
            blocked,
            redirect: if blocked { redirect } else { None },
            rewrite,
            rewrite_any_origin,
        }
    }

    /// Whether [`Blocker::response`] can change a response: `$header`, `$ipaddress`, `$permissions` or
    /// `##^responseheader`.
    pub fn has_response_modifiers(&self) -> bool {
        self.modifiers.has_response_rules()
    }

    /// Whether a canonical lowercase request host suppresses Set-Cookie.
    pub fn discards_response_cookies(&self, host: &str) -> bool {
        self.modifiers.discards_response_cookies(host)
    }

    /// Whether a response body can be rewritten: `$replace` or HTML `##^` filtering.
    pub fn has_body_modifiers(&self) -> bool {
        self.modifiers.has_body_rules()
    }

    /// Whether [`Blocker::filter_body`] should see this response (uBO's MIME, method and disposition gates, and a
    /// matching body rule). `status` is 0 when there is no response.
    #[allow(clippy::too_many_arguments)]
    pub fn body_filter_applies(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        status: i32,
        content_type: &str,
        content_disposition: &str,
    ) -> bool {
        self.modifiers.body_filter_applies(
            &BayFilterRequest::new(url, source_url, kind, method),
            status,
            content_type,
            content_disposition,
        )
    }

    /// The response body after `$replace` and HTML filtering, or `None` when it is unchanged.
    pub fn filter_body(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        content_type: &str,
        body: &[u8],
    ) -> Option<Vec<u8>> {
        self.modifiers.filter_body(
            &BayFilterRequest::new(url, source_url, kind, method),
            content_type,
            body,
        )
    }

    /// Whether any `$requestheader` rule exists: every request would otherwise ask.
    pub fn has_request_header_modifiers(&self) -> bool {
        self.modifiers.has_request_header_rules()
    }

    /// The request headers `$requestheader` rules would look at for this request; none for most requests.
    pub fn request_header_names(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
    ) -> Vec<String> {
        self.modifiers
            .request_header_names(&BayFilterRequest::new(url, source_url, kind, method))
    }

    /// Whether `$requestheader` blocks a request with these headers.
    pub fn request_headers_blocked(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        headers: &[(String, String)],
    ) -> bool {
        self.modifiers.request_headers_blocked(
            &BayFilterRequest::new(url, source_url, kind, method),
            headers,
        )
    }

    /// Whether a response is blocked by what its hostname's CNAME `alias` points to, as uBO uncloaks one with its
    /// default settings: the replay is `scheme://alias/` (`cnameReplayFullURL` off), and a main frame
    /// (`cnameIgnoreRootDocument`), an alias of the same site (`cnameIgnore1stParty`) and a request an exception let
    /// through (`cnameIgnoreExceptions`) aren't uncloaked. A `$cname` exception lifts all but `$important` blocks.
    pub(crate) fn cname_prepared(&self, hop: &BayFilterRequest, alias: &str) -> bool {
        let (url, source_url, kind, method) = (
            hop.url.as_str(),
            hop.source.as_str(),
            hop.kind.as_str(),
            hop.method.as_str(),
        );
        let host = &hop.host;
        let alias = alias.trim_end_matches('.').to_ascii_lowercase();
        if kind == "document"
            || alias.is_empty()
            || &alias == host
            || psl::domain_str(&alias).is_none()
            || psl::domain_str(&alias) == psl::domain_str(host)
        {
            return false;
        }
        let Some(at) = url.find(host.as_str()) else {
            return false;
        };
        let rest = &url[at + host.len()..];
        let port = rest.find(['/', '?', '#']).map_or(rest, |end| &rest[..end]);
        let replay = format!("{}{alias}{port}/", &url[..at]);
        let (Some(original), Ok(request)) = (
            hop.parsed(),
            Request::new(&replay, source_url, kind, method),
        ) else {
            return false;
        };
        if self.security_blocks_request(&request) {
            return true;
        }
        let engine = self.engine();
        if engine.check_network_request(original).exception.is_some() {
            return false;
        }
        let result = engine.check_network_request(&request);
        result.should_block() && (result.important || !self.modifiers.cname_excepted(source_url))
    }

    /// The response rules for a request: whether the response is blocked, headers to add, and headers to remove.
    /// `ip` is the response's remote address when the engine has one.
    pub fn response(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        ip: Option<&str>,
        headers: &[(String, String)],
    ) -> ResponseMatch {
        self.response_prepared(
            &BayFilterRequest::new(url, source_url, kind, method),
            ip,
            || std::borrow::Cow::Borrowed(headers),
        )
    }

    pub(crate) fn response_prepared<'a>(
        &self,
        hop: &BayFilterRequest,
        ip: Option<&str>,
        headers: impl FnOnce() -> std::borrow::Cow<'a, [(String, String)]>,
    ) -> ResponseMatch {
        let mut matched = self.modifiers.response(hop, ip, headers);
        // A resource by name, as a data URL the engine can answer with.
        matched.stand_in = matched
            .stand_in
            .take()
            .and_then(|name| read_lock(&self.stand_ins).get(&name).cloned());
        matched
    }

    /// Generic hiding selectors for the classes and ids a page uses.
    pub fn hidden_selectors(
        &self,
        classes: &[String],
        ids: &[String],
        exceptions: &[String],
    ) -> Vec<String> {
        let exceptions: HashSet<String> = exceptions.iter().cloned().collect();
        self.engine()
            .hidden_class_id_selectors(classes, ids, &exceptions)
    }
}

/// A request's fate, from [`Blocker::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Allow,
    Block,
    /// Answer with this `data:` URL instead.
    Redirect(String),
}

/// uBO's "trusted" scriptlets (cookie and storage writers…) may only come from uBO's own lists, as in uBO itself.
/// The mobile engines load lists from files and recognise uBO's by title; this is the permission bit they get.
pub const TRUSTED_SCRIPTLETS: u8 = 0b1;

fn list_permissions(text: &str) -> u8 {
    let ubo = text
        .lines()
        .take(12)
        .any(|line| line.starts_with("! Title: uBlock"));
    if ubo { TRUSTED_SCRIPTLETS } else { 0 }
}

/// Loads the engine cached at `cache` for `version` (a near-instant read), or builds it from the list files and
/// writes the cache for the next launch. Building parses every rule; loading only maps the serialized engine.
/// Resources aren't part of the cache, so `resources` (if given) is loaded either way. Used by the mobile engines.
pub fn load_cached(
    files: &[String],
    cache: &std::path::Path,
    version: &str,
    platform: crate::Platform,
    resources: Option<&std::path::Path>,
) -> std::io::Result<Blocker> {
    let blocker = load_engine(files, cache, version, platform)?;
    if let Some(resources) = resources {
        blocker.use_resources_file(resources);
    }
    Ok(blocker)
}

fn load_engine(
    files: &[String],
    cache: &std::path::Path,
    version: &str,
    platform: crate::Platform,
) -> std::io::Result<Blocker> {
    let header = format!("bay-adblock:{}:{version}\n", platform.cache_name());
    if let Ok(bytes) = std::fs::read(cache)
        && bytes.starts_with(header.as_bytes())
        && let Some(blocker) = Blocker::deserialize(Arc::new(PrefixSlice {
            bytes,
            offset: header.len(),
        }))
    {
        return Ok(blocker);
    }
    let texts = files
        .iter()
        .map(std::fs::read_to_string)
        .collect::<std::io::Result<Vec<_>>>()?;
    let lists: Vec<FilterList> = texts
        .iter()
        .map(|text| FilterList {
            security: false,
            text,
            hosts: false,
            permissions: list_permissions(text),
        })
        .collect();
    let blocker = Blocker::from_lists_for(&lists, platform);
    let mut bytes = header.into_bytes();
    bytes.extend(blocker.serialize());
    let draft = cache.with_extension("tmp");
    std::fs::write(&draft, &bytes)?;
    std::fs::rename(&draft, cache)?;
    Ok(blocker)
}

fn scriptlet_source(script: String) -> String {
    if script.is_empty() {
        return script;
    }
    // uBO's function resources read this object; scope it to this document's injection.
    format!("(function() {{\nconst scriptletGlobals = Object.create(null);\n{script}\n}})();")
}

struct PrefixSlice {
    bytes: Vec<u8>,
    offset: usize,
}

impl AsRef<[u8]> for PrefixSlice {
    fn as_ref(&self) -> &[u8] {
        &self.bytes[self.offset..]
    }
}

fn read_lock<T>(rw: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rw.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_lock<T>(rw: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rw.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn plain_engine(rules: &str) -> Engine {
    let mut set = FilterSet::new(false);
    set.add_filter_list(rules.to_owned(), ParseOptions::default());
    Engine::new_with_filter_set(set)
}

/// WebKit content-blocking rules for the lists, as a JSON array. WebKit compiles them itself.
pub fn content_blocking_rules(lists: &str) -> String {
    serde_json::to_string(&webkit_rules(lists)).unwrap_or_else(|_| "[]".to_owned())
}

/// One compact JSON array per line. Split the ordered rules before encoding
/// so the host can compile each list without decoding the whole array again.
pub fn content_blocking_rule_chunks(lists: &str, chunk_size: usize) -> String {
    // WebKit applies exceptions only within one compiled list. Keep the
    // first-party document exception in every chunk so the navigation delegate
    // can show the warning and honor Visit Anyway even on large feeds.
    let mut rules = webkit_rules(lists);
    let exception = adblock::content_blocking::ignore_previous_fp_documents();
    let documents = rules.last() == Some(&exception);
    if documents {
        rules.pop();
    }
    let mut bytes = Vec::new();
    for chunk in rules.chunks(chunk_size.saturating_sub(usize::from(documents)).max(1)) {
        if !bytes.is_empty() {
            bytes.push(b'\n');
        }
        let mut chunk: Vec<_> = chunk.iter().collect();
        if documents {
            chunk.push(&exception);
        }
        serde_json::to_writer(&mut bytes, &chunk).expect("WebKit rules serialize as JSON");
    }
    String::from_utf8(bytes).expect("JSON is UTF-8")
}

fn webkit_rules(lists: &str) -> Vec<adblock::content_blocking::CbRule> {
    let mut set = FilterSet::new(true);
    let lists = crate::preprocess_for(lists, crate::Platform::IosWebKit);
    set.add_filter_list(lists.into_owned(), ParseOptions::default());
    set.into_content_blocking()
        .map(|(rules, _)| rules)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const LIST: &str =
        "||ads.example^\n@@||ads.example/allowed^\nexample.com##.banner\n##.ad-slot\n";

    fn blocks_the_ad(blocker: &Blocker) -> bool {
        blocker.should_block(
            "https://ads.example/x.png",
            "https://news.example/",
            "image",
            "GET",
        )
    }

    #[test]
    fn security_rules_are_isolated_in_fresh_and_cached_engines() {
        let blocker = Blocker::from_lists(&[
            FilterList {
                text: "||ads.example^\n@@||bad.example^$all\n$removeparam=tracking",
                hosts: false,
                permissions: 0,
                security: false,
            },
            FilterList {
                text: "bad.example\n||shared.example/login^$all\n@@||bad.example/safe^$all\nsite.example##.risk",
                hosts: false,
                permissions: 0,
                security: true,
            },
        ]);
        let cached = Blocker::deserialize(Arc::new(blocker.serialize())).unwrap();
        for engine in [&blocker, &cached] {
            let counts = engine.list_counts();
            assert_eq!(counts.len(), 2);
            assert_eq!(counts[1].network_filters, 3);
            assert_eq!(counts[1].cosmetic_filters, 1);
            assert!(
                engine
                    .page_resources("https://site.example/")
                    .hide
                    .contains(&".risk".to_owned())
            );
            for (url, expected) in [
                ("https://bad.example/", true),
                ("https://bad.example/safe", false),
                ("https://shared.example/login", true),
                ("https://shared.example/public", false),
            ] {
                for kind in ["document", "subdocument", "script"] {
                    let hop = BayFilterRequest::new(url, url, kind, "GET");
                    assert_eq!(engine.security_blocked(&hop), expected, "{url} {kind}");
                    assert_eq!(
                        engine.match_prepared(&hop).blocked,
                        expected,
                        "{url} {kind}"
                    );
                }
            }
            let ad = BayFilterRequest::new(
                "https://ads.example/",
                "https://site.example/",
                "script",
                "GET",
            );
            assert!(engine.match_prepared(&ad).blocked);
            assert!(!engine.security_blocked(&ad));
            assert!(engine.cname_prepared(&ad, "bad.example"));
        }
    }

    #[test]
    fn webkit_chunks_keep_the_same_rules_in_order() {
        let expected: Vec<serde_json::Value> =
            serde_json::from_str(&content_blocking_rules(LIST)).unwrap();
        assert!(expected.len() > 2);
        for size in [2, 3, 50_000] {
            let encoded = content_blocking_rule_chunks(LIST, size);
            let chunks: Vec<Vec<serde_json::Value>> = encoded
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(chunks.len(), (expected.len() - 1).div_ceil(size - 1));
            let mut all = Vec::new();
            for mut chunk in chunks {
                assert!(chunk.len() <= size);
                assert_eq!(chunk.pop().as_ref(), expected.last());
                all.extend(chunk);
            }
            assert_eq!(all, expected[..expected.len() - 1]);
        }
    }

    #[test]
    fn a_deserialized_blocker_reads_its_rules_in_place_until_it_is_freed() {
        let file = Arc::new(Blocker::new(LIST).serialize());
        let blocker = Blocker::deserialize(file.clone()).expect("deserializes");
        // Both engines hold the file; neither took a copy.
        assert!(Arc::strong_count(&file) > 2);
        assert!(blocks_the_ad(&blocker));
        drop(blocker);
        assert_eq!(Arc::strong_count(&file), 1);
    }

    #[test]
    fn an_unaligned_file_is_copied_and_still_works() {
        // A byte past a Vec's start, which is aligned.
        struct Shifted(Vec<u8>);
        impl AsRef<[u8]> for Shifted {
            fn as_ref(&self) -> &[u8] {
                &self.0[1..]
            }
        }
        let mut shifted = vec![0];
        shifted.extend_from_slice(&Blocker::new(LIST).serialize());
        let file = Arc::new(Shifted(shifted));
        let blocker = Blocker::deserialize(file.clone()).expect("deserializes");
        assert_eq!(Arc::strong_count(&file), 1);
        assert!(blocks_the_ad(&blocker));
    }

    #[test]
    fn a_length_past_the_end_of_the_file_is_refused() {
        let bytes = Blocker::new(LIST).serialize();
        for field in 0..5 {
            let mut damaged = bytes.clone();
            let at = SERIALIZED_TAG.len() + field * 8;
            damaged[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            assert!(Blocker::deserialize(Arc::new(damaged)).is_none());
        }
    }

    #[test]
    fn blocks_listed_hosts_and_honours_exceptions() {
        let blocker = Blocker::new(LIST);
        assert!(blocker.should_block(
            "https://ads.example/pixel.js",
            "https://site.example/",
            "script",
            "GET"
        ));
        assert!(!blocker.should_block(
            "https://ads.example/allowed/x.js",
            "https://site.example/",
            "script",
            "GET"
        ));
        assert!(!blocker.should_block(
            "https://cdn.example/app.js",
            "https://site.example/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn bare_hosts_block_visits_and_subresources_only_on_label_boundaries() {
        // f73182070: Peter Lowe's bare t.co matched inside avatar and account hosts.
        for entry in ["t.co", "*.t.co"] {
            let blocker = Blocker::from_lists(&[FilterList {
                security: false,
                text: &format!("[Adblock]\n{entry}\n"),
                hosts: false,
                permissions: 0,
            }]);
            for (host, blocked) in [
                ("t.co", true),
                ("sub.t.co", true),
                ("yt3.ggpht.com", false),
                ("lh3.googleusercontent.com", false),
                ("microsoft.com", false),
                ("not.co", false),
                ("t.co.example", false),
            ] {
                for path in ["/avatar", "/t.co/avatar", "/avatar?ref=https://t.co/"] {
                    let url = format!("https://{host}{path}");
                    for kind in ["image", "document"] {
                        assert_eq!(
                            blocker.should_block(&url, "https://www.youtube.com/", kind, "GET"),
                            blocked,
                            "{entry} {kind} {url}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn returns_site_and_generic_cosmetic_rules() {
        let blocker = Blocker::new(&format!("{LIST}\nexample.com##.aside"));
        assert_eq!(
            blocker.page_resources("https://example.com/").hide,
            [".aside", ".banner"]
        );
        assert_eq!(
            blocker.hidden_selectors(&["ad-slot".to_owned()], &[], &[]),
            vec![".ad-slot".to_owned()]
        );
    }

    #[test]
    fn counts_rules_per_list_and_reads_hosts_files() {
        let blocker = Blocker::from_lists(&[
            FilterList {
                security: false,
                text: LIST,
                hosts: false,
                permissions: 0,
            },
            FilterList {
                security: false,
                text: "# hosts\n127.0.0.1 localhost\n0.0.0.0 tracker.example\n",
                hosts: true,
                permissions: 0,
            },
        ]);
        assert_eq!(
            blocker.list_counts(),
            vec![
                ListCounts {
                    network_filters: 2,
                    cosmetic_filters: 2
                },
                ListCounts {
                    network_filters: 1,
                    cosmetic_filters: 0
                },
            ]
        );
        assert!(blocker.should_block(
            "https://tracker.example/t.gif",
            "https://site.example/",
            "image",
            "GET"
        ));
    }

    #[test]
    fn survives_serialization() {
        let blocker = Blocker::from_lists(&[FilterList {
            security: false,
            text: LIST,
            hosts: false,
            permissions: 0,
        }]);
        let copy = Blocker::deserialize(Arc::new(blocker.serialize())).expect("deserializes");
        assert!(copy.should_block(
            "https://ads.example/pixel.js",
            "https://site.example/",
            "script",
            "GET"
        ));
        assert_eq!(copy.list_counts(), blocker.list_counts());
        assert_eq!(
            copy.page_resources("https://example.com/").hide,
            vec![".banner".to_owned()]
        );
        assert!(Blocker::deserialize(Arc::new(b"not an engine".to_vec())).is_none());
    }

    #[test]
    fn injects_scriptlets_from_resources() {
        let blocker = Blocker::from_lists(&[FilterList {
            security: false,
            text: "example.com##+js(bay-test)\n",
            hosts: false,
            permissions: 0,
        }]);
        assert!(
            blocker
                .page_resources("https://example.com/")
                .script
                .is_empty()
        );
        let resources = r#"[{"name":"bay-test.js","aliases":[],"kind":{"mime":"application/javascript"},"content":"Y29uc29sZS5sb2coMSk=","dependencies":[],"permission":0}]"#;
        assert!(blocker.use_resources(resources));
        assert!(
            blocker
                .page_resources("https://example.com/")
                .script
                .contains("console.log(1)")
        );
        assert!(!blocker.use_resources("{"));
        assert!(!blocker.use_resources(r#"[{"name":"broken.js","kind":{"mime":"application/javascript"},"content":"not base64!"}]"#));
        assert!(
            blocker
                .page_resources("https://example.com/")
                .script
                .contains("console.log(1)")
        );
    }

    #[test]
    fn removes_tracking_parameters_from_allowed_documents_only() {
        let blocker = Blocker::new(
            "$removeparam=fbclid\n||ads.example^$document\n@@||keep.example^$removeparam\n",
        );
        let document = |url: &str| blocker.match_request(url, url, "document", "GET");
        assert_eq!(
            document("https://news.example/story?id=1&fbclid=abc")
                .rewrite
                .as_deref(),
            Some("https://news.example/story?id=1")
        );
        assert!(
            document("https://news.example/story?id=1")
                .rewrite
                .is_none()
        );
        assert!(
            document("https://keep.example/?fbclid=abc")
                .rewrite
                .is_none()
        );
        assert!(
            document("https://news.example/story?fbclid=x&%53ignature=ab")
                .rewrite
                .is_none()
        );
        let blocked = document("https://ads.example/?fbclid=abc&X-Amz-Signature=ab");
        assert!(blocked.blocked && blocked.rewrite.is_none());
    }

    #[test]
    fn removeparam_exceptions_survive_serialization() {
        let blocker = Blocker::from_lists(&[FilterList {
            security: false,
            text: "$removeparam=fbclid\n@@||web.archive.org/*/http$removeparam\n",
            hosts: false,
            permissions: 0,
        }]);
        let copy = Blocker::deserialize(Arc::new(blocker.serialize())).expect("deserializes");
        let archived = "https://web.archive.org/web/2020/https://site.example/?fbclid=abc";
        for engine in [&blocker, &copy] {
            assert!(
                engine
                    .match_request(archived, archived, "document", "GET")
                    .rewrite
                    .is_none()
            );
            let page = "https://site.example/?fbclid=abc";
            assert_eq!(
                engine
                    .match_request(page, page, "document", "GET")
                    .rewrite
                    .as_deref(),
                Some("https://site.example/")
            );
        }
        assert!(Blocker::deserialize(Arc::new(b"BAY3".to_vec())).is_none());
        assert!(Blocker::deserialize(Arc::new(vec![1, 2, 3])).is_none());
    }

    #[test]
    fn visits_are_blocked_by_hostname_doc_and_all_rules_and_not_others() {
        let blocker = Blocker::from_lists(&[
            FilterList {
                security: false,
                text: "||host.example^\n||doc.example/page$doc\n||all.example^$all\n||path.example/ad^\n\
                       ||script.example^$script\n||off.example^\n@@||off.example^$document\n",
                hosts: false,
                permissions: 0,
            },
            FilterList {
                security: false,
                text: "0.0.0.0 hosts.example\n",
                hosts: true,
                permissions: 0,
            },
        ]);
        let visit = |url: &str| blocker.match_request(url, url, "document", "GET").blocked;
        assert!(visit("https://host.example/"));
        assert!(visit("https://www.host.example/any"));
        assert!(visit("https://doc.example/page"));
        assert!(!visit("https://doc.example/other"));
        assert!(visit("https://all.example/"));
        assert!(visit("https://hosts.example/"));
        assert!(!visit("https://path.example/ad/"));
        assert!(!visit("https://script.example/"));
        assert!(!visit("https://off.example/"));
        // A page's requests to the host are blocked as before.
        assert!(blocker.should_block(
            "https://host.example/a.js",
            "https://site.example/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn popups_follow_popup_rules_and_their_exceptions() {
        let blocker = Blocker::from_lists(&[FilterList {
            security: false,
            text: "||pop.example^$popup\n||both.example^$all\n||doc.example^$doc\n||pop.example/ok/$popup,~third-party\n\
                   @@||pop.example/allowed^$popup\n||script.example^$script\n",
            hosts: false,
            permissions: 0,
        }]);
        let opener = "https://site.example/";
        let popup = |url: &str| blocker.match_request(url, opener, "popup", "GET").blocked;
        assert!(popup("https://pop.example/x"));
        assert!(popup("https://both.example/"));
        assert!(popup("https://doc.example/"));
        assert!(!popup("https://pop.example/allowed/x"));
        assert!(!popup("https://script.example/"));
        assert!(!popup("https://site.example/next"));
        // A `$popup` rule says nothing about the host's other requests.
        assert!(!blocker.should_block("https://pop.example/x.js", opener, "script", "GET"));
        let copy = Blocker::deserialize(Arc::new(blocker.serialize())).expect("deserializes");
        assert!(
            copy.match_request("https://pop.example/x", opener, "popup", "GET")
                .blocked
        );
    }

    #[test]
    fn denyallow_rules_block_all_but_their_hosts() {
        let blocker =
            Blocker::new("*$script,3p,denyallow=good.example|cdn.example,domain=site.example\n");
        let page = "https://site.example/";
        assert!(blocker.should_block("https://ads.example/a.js", page, "script", "GET"));
        assert!(!blocker.should_block("https://good.example/a.js", page, "script", "GET"));
        assert!(!blocker.should_block("https://www.cdn.example/a.js", page, "script", "GET"));
        assert!(!blocker.should_block(
            "https://ads.example/a.js",
            "https://other.example/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn csp_rules_answer_for_documents_only_and_honour_exceptions() {
        let blocker = Blocker::new(
            "||site.example^$doc,csp=worker-src 'none'\n*$csp=script-src 'none',domain=other.example\n\
             @@||site.example/free^$csp=worker-src 'none'\n",
        );
        let policy = |url: &str, kind: &str| blocker.content_security_policy(url, url, kind);
        assert_eq!(
            policy("https://site.example/", "document").as_deref(),
            Some("worker-src 'none'")
        );
        assert_eq!(
            policy("https://other.example/", "subdocument").as_deref(),
            Some("script-src 'none'")
        );
        assert_eq!(policy("https://site.example/free", "document"), None);
        assert_eq!(policy("https://site.example/a.js", "script"), None);
        assert_eq!(policy("https://none.example/", "document"), None);
    }

    #[test]
    fn scriptlets_are_only_the_page_script() {
        let blocker = Blocker::new(
            "example.com##+js(bay-test)\nexample.com##.banner\n\
             example.com##div:has-text(Sponsored):remove()\n",
        );
        assert!(blocker.use_resources(r#"[{"name":"bay-test.js","kind":{"mime":"application/javascript"},"content":"Y29uc29sZS5sb2coMSk="}]"#));
        assert!(
            blocker
                .scriptlets("https://example.com/")
                .contains("console.log(1)")
        );
        assert!(blocker.scriptlets("https://other.example/").is_empty());
        let page = blocker.page_resources("https://example.com/");
        assert!(!page.hide.is_empty());
        assert!(!page.procedural.is_empty());
        assert_eq!(blocker.scriptlets("https://example.com/"), page.script);
    }

    #[test]
    fn returns_procedural_actions_and_respects_site_exceptions() {
        let blocker = Blocker::new(
            "example.com##div:has-text(Sponsored):remove()\nexample.com##.notice:style(color: red)\n\
             except.example.com#@#div:has-text(Sponsored):remove()\n",
        );
        let rules = blocker.page_resources("https://example.com/").procedural;
        assert!(rules.iter().any(|rule| rule["action"]["type"] == "remove"));
        assert!(
            rules
                .iter()
                .any(|rule| rule["action"]["type"] == "style"
                    && rule["action"]["arg"] == "color: red")
        );
        assert!(
            !blocker
                .page_resources("https://except.example.com/")
                .procedural
                .iter()
                .any(|rule| rule["action"]["type"] == "remove")
        );
    }

    #[test]
    fn trusted_scriptlets_require_list_permission() {
        let resource = r#"[{"name":"trusted-probe.js","kind":{"mime":"application/javascript"},"content":"Y29uc29sZS5sb2coMSk=","permission":1}]"#;
        for permissions in [0, 1] {
            let blocker = Blocker::from_lists(&[FilterList {
                security: false,
                text: "example.com##+js(trusted-probe)",
                hosts: false,
                permissions,
            }]);
            assert!(blocker.use_resources(resource));
            let script = blocker.page_resources("https://example.com/").script;
            assert_eq!(!script.is_empty(), permissions == 1);
        }
    }

    #[test]
    fn redirects_only_a_blocked_request_and_never_an_exception() {
        let blocker = Blocker::new(
            "||ads.example^$script,redirect=noopjs\n@@||ads.example/allowed^\n\
             ||cdn.example^$script,redirect-rule=noopjs\n",
        );
        assert!(blocker.use_resources(r#"[{"name":"noop.js","aliases":["noopjs"],"kind":{"mime":"application/javascript"},"content":"Lyogbm9vcCAqLw=="}]"#));
        let blocked = blocker.match_request(
            "https://ads.example/ad.js",
            "https://site.example/",
            "script",
            "GET",
        );
        assert!(blocked.blocked);
        assert_eq!(
            blocked.redirect.as_deref(),
            Some("data:application/javascript;base64,Lyogbm9vcCAqLw==")
        );
        for url in [
            "https://ads.example/allowed/script.js",
            "https://cdn.example/ad.js",
        ] {
            let allowed = blocker.match_request(url, "https://site.example/", "script", "GET");
            assert!(!allowed.blocked);
            assert!(allowed.redirect.is_none());
        }
    }

    #[test]
    fn cookie_gate_agrees_with_response_rules() {
        let blocker = Blocker::new(
            "example.com,~skip.example.com##^responseheader(refresh,Set-Cookie)\n\
             allow.example.com#@#^responseheader(set-cookie)\n\
             example.com#@#^responseheader(refresh)\n\
             safe.org##^responseheader(location)\n\
             @@||safe.org^$script\n",
        );
        for (host, expected) in [
            ("example.com", true),
            ("sub.example.com", true),
            ("notexample.com", false),
            ("skip.example.com", false),
            ("sub.allow.example.com", false),
            ("safe.org", false),
        ] {
            let url = format!("https://{host}/");
            assert_eq!(blocker.discards_response_cookies(host), expected, "{host}");
            assert_eq!(
                blocker
                    .response(&url, &url, "script", "GET", None, &[])
                    .removed_headers
                    .iter()
                    .any(|name| name == "set-cookie"),
                expected,
                "{host}"
            );
        }
    }

    #[test]
    fn negated_request_header_types_never_block_a_top_level_navigation() {
        // ffc2aabf3: the fast matcher used to include documents in every negated
        // network type and miss matching hosts spelled with a final DNS dot.
        let kinds = ["image", "script", "stylesheet", "subdocument"];
        let cookie = [("Cookie".to_owned(), "id=tracker".to_owned())];
        let source = "https://news.example/";
        for excluded in kinds {
            let blocker = Blocker::new(&format!(
                "||cdn.example^$~{excluded},requestheader=Cookie:*tracker*"
            ));
            for host in [
                "cdn.example",
                "a.cdn.example",
                "a.cdn.example.",
                "notcdn.example",
            ] {
                let url = format!("https://{host}/resource");
                for kind in kinds.into_iter().chain(["document"]) {
                    let applies =
                        host != "notcdn.example" && kind != excluded && kind != "document";
                    let names = blocker.request_header_names(&url, source, kind, "GET");
                    assert_eq!(
                        names.iter().any(|name| name == "cookie"),
                        applies,
                        "~{excluded} {kind} {url}"
                    );
                    assert_eq!(
                        blocker.request_headers_blocked(&url, source, kind, "GET", &cookie),
                        applies,
                        "~{excluded} {kind} {url}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_shared_script_is_rewritten_only_for_the_listed_pages_and_type() {
        // 8c04ba95b: flags swallowed the following options. f35606f4e: a wildcard
        // host must still reach the matcher for pages that need the replacement.
        let scope = "domain=news.example|~pay.news.example";
        let replace = r"replace=/init\(a,b\)/safe(a,b)/g";
        for options in [
            format!("script,{replace},{scope}"),
            format!("{scope},{replace},script"),
            format!("{replace},script,{scope}"),
        ] {
            let blocker = Blocker::new(&format!("||cdn.*.example^${options}"));
            for (page, listed) in [
                ("news.example", true),
                ("www.news.example", true),
                ("pay.news.example", false),
                ("checkout.pay.news.example", false),
                ("othernews.example", false),
                ("mail.google.com", false),
            ] {
                let source = format!("https://{page}/");
                let url = "https://cdn.shop.example/app.js";
                let mime = "application/javascript";
                for kind in ["script", "xmlhttprequest"] {
                    let applies = listed && kind == "script";
                    assert_eq!(
                        blocker.body_filter_applies(url, &source, kind, "GET", 200, mime, ""),
                        applies,
                        "{options} {page} {kind}"
                    );
                    let body = blocker.filter_body(
                        url,
                        &source,
                        kind,
                        "GET",
                        mime,
                        b"init(a,b);init(a,b)",
                    );
                    assert_eq!(
                        body.as_deref(),
                        applies.then_some(b"safe(a,b);safe(a,b)".as_slice()),
                        "{options} {page} {kind}"
                    );
                }
            }
        }
    }

    #[test]
    fn response_rules_block_add_and_remove_headers() {
        let blocker = Blocker::new(
            "||cdn.example^$script,header=server:nginx\n@@||cdn.example/ok.js^$script\n\
             *$doc,permissions=compute-pressure=()|idle-detection=()\n\
             stream.example##^responseheader(set-cookie)\n",
        );
        assert!(blocker.has_response_modifiers());
        let headers = [("Server".to_owned(), "nginx".to_owned())];
        let blocked = blocker.response(
            "https://cdn.example/ad.js",
            "https://site.example/",
            "script",
            "GET",
            None,
            &headers,
        );
        assert!(blocked.blocked);
        // A plain exception allows the request, and with it the response.
        let allowed = blocker.response(
            "https://cdn.example/ok.js",
            "https://site.example/",
            "script",
            "GET",
            None,
            &headers,
        );
        assert!(!allowed.blocked);
        let policy = blocker.response(
            "https://page.example/",
            "https://page.example/",
            "document",
            "GET",
            None,
            &[],
        );
        assert_eq!(
            policy.headers,
            [(
                "permissions-policy".to_owned(),
                "compute-pressure=(), idle-detection=()".to_owned()
            )]
        );
        let stream = blocker.response(
            "https://stream.example/",
            "https://stream.example/",
            "document",
            "GET",
            None,
            &[],
        );
        assert_eq!(stream.removed_headers, ["set-cookie"]);

        let copy = Blocker::deserialize(Arc::new(blocker.serialize())).expect("deserializes");
        assert!(copy.has_response_modifiers());
        assert!(
            copy.response(
                "https://cdn.example/ad.js",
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
    fn caches_the_engine_per_version() {
        let dir = std::env::temp_dir().join(format!("bay-adblock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("list.txt");
        let cache = dir.join("engine.bin");
        std::fs::write(&list, "||ads.example^\n").unwrap();
        let files = vec![list.to_string_lossy().into_owned()];
        let blocked = |blocker: &Blocker| {
            blocker.should_block(
                "https://ads.example/a.js",
                "https://site.example/",
                "script",
                "GET",
            )
        };
        let built =
            load_cached(&files, &cache, "v1", crate::Platform::AndroidChromium, None).unwrap();
        assert!(blocked(&built));
        // A cached engine is used even when the lists have changed, until the version does.
        std::fs::write(&list, "||other.example^\n").unwrap();
        let cached =
            load_cached(&files, &cache, "v1", crate::Platform::AndroidChromium, None).unwrap();
        assert!(blocked(&cached));
        let rebuilt =
            load_cached(&files, &cache, "v2", crate::Platform::AndroidChromium, None).unwrap();
        assert!(!blocked(&rebuilt));
        // Another platform's cache at the same path and version is rebuilt, not reused.
        std::fs::write(&list, "||ads.example^\n").unwrap();
        let other = load_cached(&files, &cache, "v2", crate::Platform::IosWebKit, None).unwrap();
        assert!(blocked(&other));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn typed_rules_match_the_request_types_android_sends() {
        let blocker = Blocker::new(
            "||cdn.example/gtag/js$script\n||ads.example^$subdocument\n||api.example/track$xmlhttprequest\n",
        );
        let check = |url: &str, kind: &str| {
            blocker.check(url, "https://site.example/", kind) == Check::Block
        };
        assert!(check("https://cdn.example/gtag/js?id=G-1", "script"));
        assert!(!check("https://cdn.example/gtag/js?id=G-1", "other"));
        assert!(check("https://ads.example/frame.html", "subdocument"));
        assert!(!check("https://ads.example/frame.html", "image"));
        assert!(check("https://api.example/track", "xmlhttprequest"));
        assert!(!check("https://api.example/track", "other"));
        for kind in ["stylesheet", "image", "font", "media", "document", "object"] {
            assert!(!check("https://cdn.example/gtag/js?id=G-1", kind), "{kind}");
        }
    }

    #[test]
    fn mobile_lists_trust_only_ublock_titled_lists_and_redirect_blocked_scripts() {
        let resources = r#"[
            {"name":"noop.js","aliases":[],"kind":{"mime":"application/javascript"},"content":"KCgpID0+IHt9KSgpOw=="},
            {"name":"trusted-set-cookie.js","aliases":[],"kind":{"mime":"application/javascript"},"content":"ZnVuY3Rpb24gdHJ1c3RlZFNldENvb2tpZShhLGIpe30=","permission":1},
            {"name":"set-constant.js","aliases":[],"kind":{"mime":"application/javascript"},"content":"ZnVuY3Rpb24gc2V0Q29uc3RhbnQoYSxiKXt9","permission":0}
        ]"#;
        let dir = std::env::temp_dir().join(format!("bay-adblock-trust-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ubo = dir.join("ubo.txt");
        let other = dir.join("other.txt");
        std::fs::write(&ubo, "! Title: uBlock filters\n||ads.example/ad.js$script,redirect=noop.js\nexample.com##+js(trusted-set-cookie, consent, accepted)\nexample.com##+js(set-constant, adsEnabled, false)\n").unwrap();
        std::fs::write(&other, "! Title: Another list\nother.example##+js(trusted-set-cookie, consent, accepted)\nother.example##+js(set-constant, adsEnabled, false)\n").unwrap();
        let files = vec![
            ubo.to_string_lossy().into_owned(),
            other.to_string_lossy().into_owned(),
        ];
        let blocker = load_cached(
            &files,
            &dir.join("engine.bin"),
            "v1",
            crate::Platform::AndroidChromium,
            None,
        )
        .unwrap();
        assert!(blocker.use_resources(resources));
        match blocker.check(
            "https://ads.example/ad.js",
            "https://site.example/",
            "script",
        ) {
            Check::Redirect(url) => assert!(url.starts_with("data:application/javascript;base64,")),
            other => panic!("expected a redirect, got {other:?}"),
        }
        assert_eq!(
            blocker.check(
                "https://cdn.example/app.js",
                "https://site.example/",
                "script"
            ),
            Check::Allow
        );
        // uBO's own list may use a trusted scriptlet; another list only gets the untrusted one.
        let trusted = blocker.scriptlets("https://example.com/");
        assert!(trusted.contains("consent"));
        assert!(trusted.contains("adsEnabled"));
        let untrusted = blocker.scriptlets("https://other.example/");
        assert!(untrusted.contains("adsEnabled"));
        assert!(!untrusted.contains("consent"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn old_bay8_tag_is_rejected_and_round_trip_omits_dead_exceptions() {
        let blocker = Blocker::from_lists(&[FilterList {
            security: false,
            text: concat!(
                "||ads.example^\n",
                "@@||cdn.example/ok.js^$script\n",
                "||cdn.example^$script,header=server:nginx\n",
                "site.example##^script:has-text(/adServer/i)\n",
                "#@#.generic-ad\n",
            ),
            hosts: false,
            permissions: 1,
        }]);
        let bytes = blocker.serialize();
        assert!(bytes.starts_with(b"BAY9"));

        // Old BAY8 tag must be rejected so stale caches rebuild automatically.
        let mut old_tag = bytes.clone();
        old_tag[..4].copy_from_slice(b"BAY8");
        assert!(Blocker::deserialize(Arc::new(old_tag)).is_none());

        // Serialized spec JSON must omit dead `exceptions` strings while preserving plain
        // exception behavior via the compiled binary `exceptions` engine.
        let spec_json = blocker.modifiers.serialize_spec();
        let spec_value: serde_json::Value = serde_json::from_slice(&spec_json).unwrap();
        assert!(spec_value.get("exceptions").is_none());

        let restored = Blocker::deserialize(Arc::new(bytes.clone())).expect("deserializes BAY9");
        assert_eq!(restored.serialize(), bytes, "round-trip serialize parity");

        let headers = [("Server".to_owned(), "nginx".to_owned())];
        assert!(
            restored
                .response(
                    "https://cdn.example/ad.js",
                    "https://site.example/",
                    "script",
                    "GET",
                    None,
                    &headers,
                )
                .blocked
        );
        assert!(
            !restored
                .response(
                    "https://cdn.example/ok.js",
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
    fn lazy_deserialized_blocker_is_thread_safe_and_matches_fresh_blocker() {
        let rules = concat!(
            "||ads.example^\n",
            "@@||ads.example/ok^\n",
            "||pop.example^$popup\n",
            "||prune.example/p$doc,removeparam=/^utm_/\n",
            "$removeparam=fbclid\n",
            "@@||keep.example^$removeparam\n",
            "||skip.example/r$doc,urlskip=/url=([^&]+)/ -uricomponent\n",
            "||xf.example/old$doc,uritransform=/old/new/\n",
            "||strict.example/x$script,strict3p\n",
            "||hdr.example/a.js$script,header=server:/^openresty/\n",
            "@@||hdr.example/allow.js$script\n",
            "||ip.example^$doc,ipaddress=/^198\\.51\\.100\\./\n",
            "*$doc,permissions=idle-detection=()\n",
            "||rep.example/app.js$script,replace=/adInit\\(\\)/noop()/g\n",
            "||reqhdr.example/x.js$script,requestheader=Cookie:*track*\n",
            "@@||cname-ok.example^$cname\n",
            "cookie.example##^responseheader(set-cookie)\n",
            "html.example##^script:has-text(/trackerId/i)\n",
            "/^re-html-[0-9]+\\.example$/##^div.promo\n",
            "#@#.keep-me\n",
        );
        let fresh = Blocker::from_lists(&[FilterList {
            security: false,
            text: rules,
            hosts: false,
            permissions: 1,
        }]);
        let bytes = Arc::new(fresh.serialize());
        let cached = Arc::new(Blocker::deserialize(bytes).expect("deserializes"));

        let verify = |blocker: &Blocker| {
            // Network + popup
            assert!(blocker.should_block(
                "https://ads.example/a.js",
                "https://site.example/",
                "script",
                "GET"
            ));
            assert!(!blocker.should_block(
                "https://ads.example/ok/a.js",
                "https://site.example/",
                "script",
                "GET"
            ));
            assert!(
                blocker
                    .match_request(
                        "https://pop.example/x",
                        "https://site.example/",
                        "popup",
                        "GET"
                    )
                    .blocked
            );
            // $removeparam (regex + name + exception)
            assert_eq!(
                blocker
                    .match_request(
                        "https://prune.example/p?utm_src=1&fbclid=2&id=3",
                        "https://prune.example/",
                        "document",
                        "GET"
                    )
                    .rewrite
                    .as_deref(),
                Some("https://prune.example/p?id=3")
            );
            assert!(
                blocker
                    .match_request(
                        "https://keep.example/?fbclid=2",
                        "https://keep.example/",
                        "document",
                        "GET"
                    )
                    .rewrite
                    .is_none()
            );
            // $urlskip + $uritransform + $strict3p
            assert_eq!(
                blocker
                    .match_request(
                        "https://skip.example/r?url=https%3A%2F%2Fdest.example%2F",
                        "https://site.example/",
                        "document",
                        "GET"
                    )
                    .rewrite
                    .as_deref(),
                Some("https://dest.example/")
            );
            assert_eq!(
                blocker
                    .match_request(
                        "https://xf.example/old",
                        "https://xf.example/",
                        "document",
                        "GET"
                    )
                    .rewrite
                    .as_deref(),
                Some("https://xf.example/new")
            );
            assert!(blocker.should_block(
                "https://strict.example/x",
                "https://www.strict.example/",
                "script",
                "GET"
            ));
            // $header + plain exception + $ipaddress + $permissions + ##^responseheader
            let nginx = [("Server".to_owned(), "openresty/1.2".to_owned())];
            assert!(
                blocker
                    .response(
                        "https://hdr.example/a.js",
                        "https://site.example/",
                        "script",
                        "GET",
                        None,
                        &nginx
                    )
                    .blocked
            );
            assert!(
                !blocker
                    .response(
                        "https://hdr.example/allow.js",
                        "https://site.example/",
                        "script",
                        "GET",
                        None,
                        &nginx
                    )
                    .blocked
            );
            assert!(
                blocker
                    .response(
                        "https://ip.example/",
                        "https://ip.example/",
                        "document",
                        "GET",
                        Some("198.51.100.7"),
                        &[]
                    )
                    .blocked
            );
            assert_eq!(
                blocker
                    .response(
                        "https://page.example/",
                        "https://page.example/",
                        "document",
                        "GET",
                        None,
                        &[]
                    )
                    .headers,
                [(
                    "permissions-policy".to_owned(),
                    "idle-detection=()".to_owned()
                )]
            );
            assert!(blocker.discards_response_cookies("cookie.example"));
            // $replace
            assert!(blocker.body_filter_applies(
                "https://rep.example/app.js",
                "https://rep.example/",
                "script",
                "GET",
                200,
                "application/javascript",
                ""
            ));
            assert_eq!(
                blocker
                    .filter_body(
                        "https://rep.example/app.js",
                        "https://rep.example/",
                        "script",
                        "GET",
                        "application/javascript",
                        b"adInit();keep();"
                    )
                    .as_deref(),
                Some(b"noop();keep();".as_slice())
            );
            // $requestheader
            assert_eq!(
                blocker.request_header_names(
                    "https://reqhdr.example/x.js",
                    "https://site.example/",
                    "script",
                    "GET"
                ),
                ["cookie"]
            );
            assert!(blocker.request_headers_blocked(
                "https://reqhdr.example/x.js",
                "https://site.example/",
                "script",
                "GET",
                &[("Cookie".to_owned(), "id=track123".to_owned())]
            ));
            // $cname
            for (site, blocked) in [("cname-ok.example", false), ("other.example", true)] {
                let request = BayFilterRequest::new(
                    &format!("https://sub.{site}/a.js"),
                    &format!("https://{site}/"),
                    "script",
                    "GET",
                );
                assert_eq!(
                    blocker.cname_prepared(&request, "ads.example"),
                    blocked,
                    "{site}"
                );
            }
            // HTML ##^ (plain host + regex host)
            let html_out = blocker
                .filter_body(
                    "https://html.example/",
                    "https://html.example/",
                    "document",
                    "GET",
                    "text/html",
                    b"<html><script>var trackerId=1;</script><script>ok()</script></html>",
                )
                .unwrap();
            let html_text = String::from_utf8(html_out).unwrap();
            assert!(!html_text.contains("trackerId") && html_text.contains("ok()"));
            let re_html_out = blocker
                .filter_body(
                    "https://re-html-42.example/",
                    "https://re-html-42.example/",
                    "document",
                    "GET",
                    "text/html",
                    b"<html><div class=\"promo\">ad</div><p>keep</p></html>",
                )
                .unwrap();
            let re_html_text = String::from_utf8(re_html_out).unwrap();
            assert!(!re_html_text.contains("promo") && re_html_text.contains("keep"));
            // Generic cosmetic exception
            assert!(
                blocker
                    .page_resources("https://any.example/")
                    .exceptions
                    .contains(&".keep-me".to_owned())
            );
        };

        verify(&fresh);
        // Exercise concurrent lazy initialization of OnceLock matchers, regexes, AhoCorasick,
        // and HTML procedures from 8 threads simultaneously.
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let blocker = cached.clone();
                scope.spawn(move || {
                    for _ in 0..10 {
                        verify(&blocker);
                    }
                });
            }
        });
    }

    #[test]
    fn an_engine_keeps_the_bytes_it_checked() {
        /// Gives the engine once, and nothing to who asks again.
        struct Once(Vec<u8>, std::sync::atomic::AtomicBool);
        impl AsRef<[u8]> for Once {
            fn as_ref(&self) -> &[u8] {
                let asked = self.1.swap(true, std::sync::atomic::Ordering::Relaxed);
                if asked { &[] } else { &self.0 }
            }
        }
        let data = Engine::default().serialize();
        let length = data.len();
        let mut engine = Engine::default();
        engine
            .deserialize_shared(Arc::new(Once(data, Default::default())), 0..length)
            .expect("deserializes");
        assert_eq!(engine.serialize().len(), length);
    }
}
