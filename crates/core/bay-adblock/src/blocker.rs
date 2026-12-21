use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use adblock::Engine;
use adblock::engine::{SERIALIZED_HEADER_LENGTH, SharedBytes};
use adblock::lists::{FilterFormat, FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::{InMemoryResourceStorage, PermissionMask, ResourceType};
use serde::Serialize;

use crate::modifiers::{self, Modifiers, ResponseMatch, Spec};

/// A network and cosmetic filter engine built from filter list text. Safe to share between threads.
pub struct Blocker {
    engine: Mutex<Engine>,
    popups: Mutex<Engine>,
    modifiers: Modifiers,
    stand_ins: Mutex<HashMap<String, String>>,
}

const SERIALIZED_TAG: &[u8; 4] = b"BAY6";

fn engine_padding(offset: usize) -> usize {
    offset.wrapping_add(SERIALIZED_HEADER_LENGTH).wrapping_neg() % 8
}

#[derive(Serialize)]
pub struct CosmeticResources {
    pub hide: Vec<String>,
    pub exceptions: Vec<String>,
    pub generichide: bool,
}

pub struct FilterList<'a> {
    pub text: &'a str,
    pub hosts: bool,
    /// Permission bit 1 allows uBO's trusted scriptlets; grant only to Bay's uAssets catalogue entries.
    pub permissions: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCounts {
    pub network_filters: u32,
    pub cosmetic_filters: u32,
}

#[derive(Serialize)]
pub struct PageResources {
    pub hide: Vec<String>,
    pub exceptions: Vec<String>,
    pub generichide: bool,
    pub script: String,
    pub procedural: Vec<serde_json::Value>,
}

#[derive(Default)]
pub struct RequestMatch {
    pub blocked: bool,
    pub redirect: Option<String>,
    pub rewrite: Option<String>,
    pub rewrite_any_origin: bool,
}

impl Blocker {
    pub fn new(lists: &str) -> Self {
        let extracted = crate::modifiers::extract(lists, false);
        let adapted = crate::adapt::adapt(&extracted.list);
        Self::from_engines(
            engine_from_rules(adapted.main),
            engine_from_rules(adapted.popups),
            Modifiers::new(extracted.spec),
        )
    }

    pub fn from_lists(lists: &[FilterList]) -> Self {
        Self::from_lists_for(lists, crate::Platform::DesktopChromium)
    }

    pub fn from_lists_for(lists: &[FilterList], platform: crate::Platform) -> Self {
        let mut set = FilterSet::new(false);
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
            set.add_filter_list(
                text,
                ParseOptions {
                    format,
                    permissions: PermissionMask::from_bits(list.permissions),
                    ..ParseOptions::default()
                },
            );
        }
        Self::from_engines(
            Engine::new_with_filter_set(set),
            engine_from_rules(popups),
            Modifiers::new(spec),
        )
    }

    fn from_engines(engine: Engine, popups: Engine, modifiers: Modifiers) -> Self {
        Self {
            engine: Mutex::new(engine),
            popups: Mutex::new(popups),
            modifiers,
            stand_ins: Mutex::new(HashMap::new()),
        }
    }

    fn engine(&self) -> MutexGuard<'_, Engine> {
        lock(&self.engine)
    }

    pub fn serialize(&self) -> Vec<u8> {
        let main = self.engine().serialize();
        let popups = lock(&self.popups).serialize();
        let spec = serde_json::to_vec(self.modifiers.spec()).unwrap_or_default();
        let mut data = Vec::with_capacity(
            SERIALIZED_TAG.len() + 24 + 14 + main.len() + popups.len() + spec.len(),
        );
        data.extend_from_slice(SERIALIZED_TAG);
        for length in [main.len(), popups.len(), spec.len()] {
            data.extend_from_slice(&(length as u64).to_le_bytes());
        }
        for engine in [&main, &popups] {
            data.resize(data.len() + engine_padding(data.len()), 0);
            data.extend_from_slice(engine);
        }
        data.extend_from_slice(&spec);
        data
    }

    pub fn deserialize(file: SharedBytes) -> Option<Self> {
        let data: &[u8] = (*file).as_ref();
        let rest = data.strip_prefix(SERIALIZED_TAG)?;
        let (main_len, rest) = rest.split_first_chunk::<8>()?;
        let (popup_len, rest) = rest.split_first_chunk::<8>()?;
        let (spec_len, _) = rest.split_first_chunk::<8>()?;
        let section = |start: usize, len: &[u8; 8]| {
            let len = usize::try_from(u64::from_le_bytes(*len)).ok()?;
            Some(start..start.checked_add(len)?)
        };
        let header = SERIALIZED_TAG.len() + 24;
        let main = section(header + engine_padding(header), main_len)?;
        let popups = section(main.end.checked_add(engine_padding(main.end))?, popup_len)?;
        let spec = data.get(section(popups.end, spec_len)?)?;
        let read = |range| {
            let mut engine = Engine::default();
            engine.deserialize_shared(file.clone(), range).ok()?;
            Some(engine)
        };
        Some(Self::from_engines(
            read(main)?,
            read(popups)?,
            Modifiers::new(serde_json::from_slice(spec).ok()?),
        ))
    }

    pub fn list_counts(&self) -> Vec<ListCounts> {
        self.engine()
            .get_debug_info()
            .source_info
            .iter()
            .map(|s| ListCounts {
                network_filters: s.network_filter_count,
                cosmetic_filters: s.cosmetic_filter_count,
            })
            .collect()
    }

    pub fn use_resources(&self, json: &str) -> bool {
        let Ok(resources) = serde_json::from_str::<Vec<adblock::resources::Resource>>(json) else {
            return false;
        };
        let mut storage = InMemoryResourceStorage::default();
        let wanted: HashSet<&str> = self.modifiers.stand_ins().collect();
        let mut stand_ins = HashMap::new();
        for resource in resources {
            if let ResourceType::Mime(mime) = &resource.kind {
                let mime: &str = mime.into();
                for name in std::iter::once(&resource.name).chain(&resource.aliases) {
                    if wanted.contains(name.as_str()) {
                        stand_ins.insert(
                            name.clone(),
                            format!("data:{mime};base64,{}", resource.content),
                        );
                    }
                }
            }
            if storage.add_resource(resource).is_err() {
                return false;
            }
        }
        self.engine().use_resource_storage(storage);
        *lock(&self.stand_ins) = stand_ins;
        true
    }

    fn merge_cosmetic_exceptions(&self, engine_exceptions: HashSet<String>) -> Vec<String> {
        let mut exceptions: Vec<String> = engine_exceptions
            .into_iter()
            .chain(self.modifiers.cosmetic_exceptions().iter().cloned())
            .collect();
        exceptions.sort();
        exceptions.dedup();
        exceptions
    }

    pub fn page_resources(&self, url: &str) -> PageResources {
        let resources = self.engine().url_cosmetic_resources(url);
        let mut hide: Vec<String> = resources.hide_selectors.into_iter().collect();
        hide.sort();
        let mut procedural: Vec<String> = resources.procedural_actions.into_iter().collect();
        procedural.sort();
        PageResources {
            hide,
            exceptions: self.merge_cosmetic_exceptions(resources.exceptions),
            generichide: resources.generichide,
            script: scriptlet_source(resources.injected_script),
            procedural: procedural
                .into_iter()
                .filter_map(|r| serde_json::from_str(&r).ok())
                .collect(),
        }
    }

    pub fn scriptlets(&self, url: &str) -> String {
        scriptlet_source(self.engine().url_cosmetic_resources(url).injected_script)
    }

    pub fn check(&self, url: &str, source_url: &str, kind: &str) -> Check {
        let result = self.match_request(url, source_url, kind, "GET");
        match (result.blocked, result.redirect) {
            (true, Some(redirect)) => Check::Redirect(redirect),
            (true, None) => Check::Block,
            _ => Check::Allow,
        }
    }

    pub fn use_resources_file(&self, path: &std::path::Path) -> bool {
        std::fs::read_to_string(path).is_ok_and(|json| self.use_resources(&json))
    }

    pub fn should_block(&self, url: &str, source_url: &str, kind: &str, method: &str) -> bool {
        self.match_request(url, source_url, kind, method).blocked
    }

    pub fn content_security_policy(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
    ) -> Option<String> {
        self.engine()
            .get_csp_directives(&Request::new(url, source_url, kind, "GET").ok()?)
    }

    fn blocks_popup(&self, url: &str, source_url: &str, method: &str) -> bool {
        let Ok(request) = Request::new(url, source_url, "document", method) else {
            return false;
        };
        let popup = lock(&self.popups).check_network_request(&request);
        popup.exception.is_none()
            && (popup.should_block()
                || self.engine().check_network_request(&request).should_block())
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
        let Ok(request) = Request::new(url, source_url, kind, method) else {
            return RequestMatch::default();
        };
        let result = self.engine().check_network_request(&request);
        let engine_blocked = result.should_block();
        let redirect = engine_blocked.then_some(result.redirect).flatten();
        let (blocked, rewrite, rewrite_any_origin) = self.modifiers.request(
            url,
            source_url,
            kind,
            method,
            engine_blocked,
            result.rewritten_url,
        );
        RequestMatch {
            blocked,
            redirect: blocked.then_some(redirect).flatten(),
            rewrite,
            rewrite_any_origin,
        }
    }

    pub fn has_response_modifiers(&self) -> bool {
        self.modifiers.has_response_rules()
    }

    pub fn has_body_modifiers(&self) -> bool {
        self.modifiers.has_body_rules()
    }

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
            url,
            source_url,
            kind,
            method,
            status,
            content_type,
            content_disposition,
        )
    }

    pub fn filter_body(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        content_type: &str,
        body: &[u8],
    ) -> Option<Vec<u8>> {
        self.modifiers
            .filter_body(url, source_url, kind, method, content_type, body)
    }

    pub fn has_request_header_modifiers(&self) -> bool {
        self.modifiers.has_request_header_rules()
    }

    pub fn request_header_names(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
    ) -> Vec<String> {
        self.modifiers
            .request_header_names(url, source_url, kind, method)
    }

    pub fn request_headers_blocked(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        headers: &[(String, String)],
    ) -> bool {
        self.modifiers
            .request_headers_blocked(url, source_url, kind, method, headers)
    }

    pub fn cname_blocked(
        &self,
        url: &str,
        alias: &str,
        source_url: &str,
        kind: &str,
        method: &str,
    ) -> bool {
        let host = modifiers::host_of(url);
        let alias = alias.trim_end_matches('.').to_ascii_lowercase();
        if kind == "document"
            || alias.is_empty()
            || alias == host
            || psl::domain_str(&alias).is_none()
            || psl::domain_str(&alias) == psl::domain_str(&host)
        {
            return false;
        }
        let Some(at) = url.find(host.as_str()) else {
            return false;
        };
        let rest = &url[at + host.len()..];
        let port = rest.find(['/', '?', '#']).map_or(rest, |end| &rest[..end]);
        let replay = format!("{}{alias}{port}/", &url[..at]);
        let (Ok(original), Ok(request)) = (
            Request::new(url, source_url, kind, method),
            Request::new(&replay, source_url, kind, method),
        ) else {
            return false;
        };
        let engine = self.engine();
        if engine.check_network_request(&original).exception.is_some() {
            return false;
        }
        let result = engine.check_network_request(&request);
        result.should_block() && (result.important || !self.modifiers.cname_excepted(source_url))
    }

    pub fn response(
        &self,
        url: &str,
        source_url: &str,
        kind: &str,
        method: &str,
        ip: Option<&str>,
        headers: &[(String, String)],
    ) -> ResponseMatch {
        let mut matched = self
            .modifiers
            .response(url, source_url, kind, method, ip, headers);
        matched.stand_in = matched
            .stand_in
            .take()
            .and_then(|name| lock(&self.stand_ins).get(&name).cloned());
        matched
    }

    pub fn cosmetic_resources(&self, url: &str) -> CosmeticResources {
        let resources = self.engine().url_cosmetic_resources(url);
        CosmeticResources {
            hide: resources.hide_selectors.into_iter().collect(),
            exceptions: self.merge_cosmetic_exceptions(resources.exceptions),
            generichide: resources.generichide,
        }
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Allow,
    Block,
    Redirect(String),
}

pub const TRUSTED_SCRIPTLETS: u8 = 0b1;

fn list_permissions(text: &str) -> u8 {
    let ubo = text
        .lines()
        .take(12)
        .any(|line| line.starts_with("! Title: uBlock"));
    if ubo { TRUSTED_SCRIPTLETS } else { 0 }
}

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
        && let Some(blocker) = bytes
            .strip_prefix(header.as_bytes())
            .and_then(|b| Blocker::deserialize(std::sync::Arc::new(b.to_vec())))
    {
        return Ok(blocker);
    }
    let texts: Vec<String> = files
        .iter()
        .map(std::fs::read_to_string)
        .collect::<std::io::Result<_>>()?;
    let lists: Vec<FilterList> = texts
        .iter()
        .map(|text| FilterList {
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
        script
    } else {
        format!("(function() {{\nconst scriptletGlobals = Object.create(null);\n{script}\n}})();")
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn engine_from_rules(rules: String) -> Engine {
    let mut set = FilterSet::new(false);
    set.add_filter_list(rules, ParseOptions::default());
    Engine::new_with_filter_set(set)
}

pub fn content_blocking_rules(lists: &str) -> String {
    serde_json::to_string(&webkit_rules(lists)).unwrap_or_else(|_| "[]".to_owned())
}

pub fn content_blocking_rule_chunks(lists: &str, chunk_size: usize) -> String {
    let rules = webkit_rules(lists);
    let mut bytes = Vec::new();
    for chunk in rules.chunks(chunk_size.max(1)) {
        if !bytes.is_empty() {
            bytes.push(b'\n');
        }
        serde_json::to_writer(&mut bytes, chunk).expect("WebKit rules serialize as JSON");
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
    fn webkit_chunks_keep_the_same_rules_in_order() {
        let expected: Vec<serde_json::Value> =
            serde_json::from_str(&content_blocking_rules(LIST)).unwrap();
        assert!(expected.len() > 2);
        for size in [1, 2, 50_000] {
            let encoded = content_blocking_rule_chunks(LIST, size);
            let chunks: Vec<Vec<serde_json::Value>> = encoded
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(chunks.len(), expected.len().div_ceil(size));
            assert_eq!(chunks.concat(), expected);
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
        for field in 0..3 {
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
    fn returns_site_and_generic_cosmetic_rules() {
        let blocker = Blocker::new(LIST);
        assert_eq!(
            blocker.cosmetic_resources("https://example.com/").hide,
            vec![".banner".to_owned()]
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
                text: LIST,
                hosts: false,
                permissions: 0,
            },
            FilterList {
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
        let blocked = document("https://ads.example/?fbclid=abc");
        assert!(blocked.blocked && blocked.rewrite.is_none());
    }

    #[test]
    fn removeparam_exceptions_survive_serialization() {
        let blocker = Blocker::from_lists(&[FilterList {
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
                text: "||host.example^\n||doc.example/page$doc\n||all.example^$all\n||path.example/ad^\n\
                       ||script.example^$script\n||off.example^\n@@||off.example^$document\n",
                hosts: false,
                permissions: 0,
            },
            FilterList {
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
    fn converts_lists_to_webkit_rules() {
        let rules: serde_json::Value = serde_json::from_str(&content_blocking_rules(LIST)).unwrap();
        let text = rules.to_string();
        assert!(rules.as_array().is_some_and(|rules| !rules.is_empty()));
        assert!(text.contains("ads\\\\.example") || text.contains("ads\\.example"));
        assert!(text.contains("css-display-none"));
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
        let resources = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/resources/resources.json"
        ))
        .unwrap();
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
        assert!(blocker.use_resources(&resources));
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
}
