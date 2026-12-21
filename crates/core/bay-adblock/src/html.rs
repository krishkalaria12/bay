//! uBO's HTML filtering (`##^selector`): remove matching elements from a response before rendering.

use std::collections::{HashMap, HashSet};

use ego_tree::NodeId;
use scraper::{ElementRef, Html, Selector};

use crate::modifiers::{
    Pattern, delimited, domain_list_matches, entity_stem, parse_domains, split_html_rule,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlSpec {
    pub domains: Vec<String>,
    pub selector: String,
    pub exception: bool,
}

impl HtmlSpec {
    pub fn parse(line: &str) -> Option<Self> {
        let (exception, domains, selector) = split_html_rule(line)?;
        let selector = selector.trim();
        if selector.is_empty() || selector.starts_with("responseheader(") {
            return None;
        }
        let domains = if host_regex(domains).is_some() {
            vec![domains.to_owned()]
        } else {
            parse_domains(domains)
        };
        if !exception && domains.is_empty() {
            return None;
        }
        Some(Self {
            domains,
            selector: selector.to_owned(),
            exception,
        })
    }
}

const NOT_INDEXABLE: [char; 3] = ['*', '?', '/'];

fn host_regex(domains: &str) -> Option<&str> {
    domains.strip_prefix('/')?.strip_suffix('/')
}

#[derive(Default)]
pub struct HtmlRules {
    rules: Vec<HtmlSpec>,
    hosts: HashMap<String, Vec<usize>>,
    entities: HashMap<String, Vec<usize>>,
    regexes: Vec<(usize, Pattern)>,
    others: Vec<usize>,
}

impl HtmlRules {
    pub fn new(rules: Vec<HtmlSpec>) -> Self {
        let mut index = Self::default();
        for (at, rule) in rules.iter().enumerate() {
            let mut indexed = false;
            for domain in rule.domains.iter().filter(|d| !d.starts_with('~')) {
                if let Some(pat) = host_regex(domain) {
                    if let Some(pat) = Pattern::new(pat, "") {
                        index.regexes.push((at, pat));
                    }
                } else if let Some(entity) = domain
                    .strip_suffix(".*")
                    .filter(|e| !e.contains(NOT_INDEXABLE))
                {
                    index
                        .entities
                        .entry(entity.to_owned())
                        .or_default()
                        .push(at);
                } else if domain.contains(NOT_INDEXABLE) {
                    index.others.push(at);
                } else {
                    index.hosts.entry(domain.clone()).or_default().push(at);
                }
                indexed = true;
            }
            if !indexed {
                index.others.push(at);
            }
        }
        index.rules = rules;
        index
    }

    pub fn is_empty(&self) -> bool {
        self.rules.iter().all(|rule| rule.exception)
    }

    pub fn for_host(&self, host: &str) -> Vec<&HtmlSpec> {
        let mut found: Vec<usize> = labels(host)
            .filter_map(|l| self.hosts.get(l))
            .chain(
                entity_stem(host)
                    .into_iter()
                    .flat_map(labels)
                    .filter_map(|l| self.entities.get(l)),
            )
            .flatten()
            .chain(&self.others)
            .copied()
            .filter(|&at| domain_list_matches(&self.rules[at].domains, host))
            .collect();
        found.extend(
            self.regexes
                .iter()
                .filter(|(_, pat)| pat.is_match(host))
                .map(|(at, _)| *at),
        );
        found.sort_unstable();
        found.dedup();
        found.into_iter().map(|at| &self.rules[at]).collect()
    }

    pub fn applies(&self, host: &str) -> bool {
        self.for_host(host).iter().any(|rule| !rule.exception)
    }
}

fn labels(host: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(host), |rest| rest.split_once('.').map(|(_, r)| r))
}

pub fn filter(document: &mut Html, rules: &[&HtmlSpec]) -> bool {
    let exceptions: HashSet<&str> = rules
        .iter()
        .filter(|r| r.exception)
        .map(|r| r.selector.as_str())
        .collect();
    let mut changed = false;
    for rule in rules {
        if !rule.exception && !exceptions.contains(rule.selector.as_str()) {
            changed |= apply(document, &rule.selector);
        }
    }
    changed
}

fn apply(document: &mut Html, selector: &str) -> bool {
    let Some(procedure) = Procedure::parse(selector) else {
        return false;
    };
    let mut changed = false;
    for id in procedure.exec(document, None) {
        if let Some(mut node) = document.tree.get_mut(id)
            && node.parent().is_some()
        {
            node.detach();
            changed = true;
        }
    }
    changed
}

struct Procedure {
    base: String,
    steps: Vec<Step>,
}

enum Step {
    Select(String),
    HasText(TextMatcher),
    Upward(Upward),
    Has(Box<Procedure>),
    Not(Box<Procedure>),
    Content(String),
    MinTextLength(usize),
}

enum Upward {
    Distance(usize),
    Selector(String),
}

enum TextMatcher {
    Literal(String),
    Regex(Pattern),
}

impl TextMatcher {
    fn parse(argument: &str) -> Option<Self> {
        let arg = unquote(argument.trim());
        if arg.is_empty() {
            return Some(Self::Literal(String::new()));
        }
        if let Some((pat, flags)) =
            delimited(&arg, '/').filter(|(_, f)| f.chars().all(|c| c.is_ascii_alphabetic()))
        {
            return Some(Self::Regex(Pattern::new(pat, flags)?));
        }
        Some(Self::Literal(arg.replace("\\'", "'").replace("\\\"", "\"")))
    }

    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Literal(lit) => text.contains(lit.as_str()),
            Self::Regex(re) => re.is_match(text),
        }
    }
}

impl Procedure {
    fn parse(selector: &str) -> Option<Self> {
        let selector = selector.trim();
        if selector.is_empty() {
            return None;
        }
        let (mut base, mut steps) = (String::new(), Vec::new());
        let (mut segment_start, mut at) = (0, 0);
        while let Some((colon, name, arg, after)) = next_pseudo_call(selector, at).ok()? {
            at = after;
            let procedural = match name {
                "has" | "not" => contains_procedural(arg),
                _ => is_procedural(name),
            };
            if !procedural {
                continue;
            }
            let segment = selector[segment_start..colon].trim();
            if steps.is_empty() {
                base = segment.to_owned();
            } else if !segment.is_empty() {
                steps.push(Step::Select(segment.to_owned()));
            }
            let arg = arg.trim();
            let step = match name {
                "has-text" => Step::HasText(TextMatcher::parse(arg)?),
                "upward" | "nth-ancestor" => Step::Upward(
                    arg.parse::<usize>()
                        .ok()
                        .filter(|&d| (1..256).contains(&d))
                        .map(Upward::Distance)
                        .or_else(|| {
                            Selector::parse(arg)
                                .ok()
                                .map(|_| Upward::Selector(arg.to_owned()))
                        })?,
                ),
                "has" | "if" => Step::Has(Box::new(Self::parse(arg)?)),
                "not" | "if-not" => Step::Not(Box::new(Self::parse(arg)?)),
                "content" => Step::Content(arg.to_owned()),
                "min-text-length" => Step::MinTextLength(arg.parse().ok()?),
                _ => return None,
            };
            steps.push(step);
            segment_start = after;
        }
        let tail = selector[segment_start..].trim();
        if steps.is_empty() {
            base = tail.to_owned();
        } else if !tail.is_empty() {
            steps.push(Step::Select(tail.to_owned()));
        }
        (!(base.is_empty() && steps.is_empty())).then_some(Self { base, steps })
    }

    fn exec(&self, document: &Html, input: Option<NodeId>) -> Vec<NodeId> {
        let mut nodes = match (input, self.base.is_empty()) {
            (None, true) => vec![document.tree.root().id()],
            (Some(id), true) => vec![id],
            (input, false) => select(document, input, &self.base),
        };
        for step in &self.steps {
            if nodes.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for id in nodes {
                step.apply(document, id, &mut next);
            }
            nodes = next;
        }
        nodes
    }

    fn test(&self, document: &Html, node: NodeId) -> bool {
        !self.exec(document, Some(node)).is_empty()
    }
}

impl Step {
    fn apply(&self, document: &Html, node: NodeId, out: &mut Vec<NodeId>) {
        match self {
            Self::Select(selector) => {
                let selector = selector.trim_start();
                if let Some(rest) = selector.strip_prefix('>') {
                    select_children(document, node, rest.trim(), out);
                } else if let Some(rest) = selector.strip_prefix('+') {
                    if let Ok(sel) = Selector::parse(rest.trim())
                        && let Some(sib) = document
                            .tree
                            .get(node)
                            .and_then(|n| n.next_siblings().find_map(ElementRef::wrap))
                        && sel.matches(&sib)
                    {
                        out.push(sib.id());
                    }
                } else if let Some(rest) = selector.strip_prefix('~') {
                    if let Ok(sel) = Selector::parse(rest.trim())
                        && let Some(n) = document.tree.get(node)
                    {
                        out.extend(
                            n.next_siblings()
                                .filter_map(ElementRef::wrap)
                                .filter(|e| sel.matches(e))
                                .map(|e| e.id()),
                        );
                    }
                } else if !selector.is_empty() {
                    out.extend(select(document, Some(node), selector));
                }
            }
            Self::HasText(matcher) => {
                if matcher.matches(&text_content(document, node)) {
                    out.push(node);
                }
            }
            Self::Upward(Upward::Distance(d)) => {
                if let Some(target) = document
                    .tree
                    .get(node)
                    .and_then(|n| n.ancestors().filter(|a| a.value().is_element()).nth(*d - 1))
                {
                    out.push(target.id());
                }
            }
            Self::Upward(Upward::Selector(sel)) => {
                if let Ok(sel) = Selector::parse(sel)
                    && let Some(target) = document.tree.get(node).and_then(|n| {
                        n.ancestors()
                            .filter_map(ElementRef::wrap)
                            .find(|e| sel.matches(e))
                    })
                {
                    out.push(target.id());
                }
            }
            Self::Has(proc) => {
                if proc.test(document, node) {
                    out.push(node);
                }
            }
            Self::Not(proc) => {
                if !proc.test(document, node) {
                    out.push(node);
                }
            }
            Self::Content(selector) => {
                if let Some(el) = document.tree.get(node).and_then(ElementRef::wrap)
                    && el.value().name() == "template"
                    && let Ok(sel) = Selector::parse(selector)
                {
                    out.extend(el.select(&sel).map(|e| e.id()));
                }
            }
            Self::MinTextLength(min) => {
                if text_content(document, node).chars().count() >= *min {
                    out.push(node);
                }
            }
        }
    }
}

fn select(document: &Html, input: Option<NodeId>, selector: &str) -> Vec<NodeId> {
    let Ok(sel) = Selector::parse(selector) else {
        return Vec::new();
    };
    match input {
        None => document.select(&sel).map(|e| e.id()).collect(),
        Some(id) => document
            .tree
            .get(id)
            .and_then(ElementRef::wrap)
            .map(|el| el.select(&sel).map(|e| e.id()).collect())
            .unwrap_or_default(),
    }
}

fn select_children(document: &Html, node: NodeId, selector: &str, out: &mut Vec<NodeId>) {
    let Ok(sel) = Selector::parse(selector) else {
        return;
    };
    if let Some(n) = document.tree.get(node)
        && (n.value().is_element() || node == document.tree.root().id())
    {
        out.extend(
            n.children()
                .filter_map(ElementRef::wrap)
                .filter(|c| sel.matches(c))
                .map(|c| c.id()),
        );
    }
}

fn text_content(document: &Html, id: NodeId) -> String {
    document
        .tree
        .get(id)
        .map(|node| {
            node.descendants()
                .filter_map(|d| d.value().as_text())
                .map(|t| t.text.as_ref())
                .collect()
        })
        .unwrap_or_default()
}

fn is_procedural(name: &str) -> bool {
    matches!(
        name,
        "has-text" | "upward" | "nth-ancestor" | "content" | "min-text-length" | "if" | "if-not"
    )
}

/// Scans `selector` from `at` for the next `:name(arg)` pseudo-call; `Err(())` on unbalanced parens.
fn next_pseudo_call(
    selector: &str,
    mut at: usize,
) -> Result<Option<(usize, &str, &str, usize)>, ()> {
    let bytes = selector.as_bytes();
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at = (at + 2).min(bytes.len()),
            b'\'' | b'"' => at = skip_quoted(selector, at),
            b'[' => at = skip_bracketed(selector, at),
            b':' => {
                let name_start = at + 1;
                let mut end = name_start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-')
                {
                    end += 1;
                }
                if bytes.get(end) != Some(&b'(') {
                    at = end;
                    continue;
                }
                let (arg, after) = balanced_argument(selector, end).ok_or(())?;
                return Ok(Some((at, &selector[name_start..end], arg, after)));
            }
            _ => at += 1,
        }
    }
    Ok(None)
}

fn contains_procedural(selector: &str) -> bool {
    let mut at = 0;
    loop {
        match next_pseudo_call(selector, at) {
            Err(()) => return true,
            Ok(None) => return false,
            Ok(Some((_, name, arg, after))) => {
                if is_procedural(name)
                    || (matches!(name, "has" | "not") && contains_procedural(arg))
                {
                    return true;
                }
                at = after;
            }
        }
    }
}

fn balanced_argument(text: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let (mut depth, mut brackets, mut at) = (0usize, 0usize, open);
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'\'' | b'"' => at = skip_quoted(text, at),
            b'[' => {
                brackets += 1;
                at += 1;
            }
            b']' => {
                brackets = brackets.saturating_sub(1);
                at += 1;
            }
            b'(' if brackets == 0 => {
                depth += 1;
                at += 1;
            }
            b')' if brackets == 0 => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((&text[open + 1..at], at + 1));
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
    None
}

fn skip_quoted(text: &str, open: usize) -> usize {
    let bytes = text.as_bytes();
    let quote = bytes[open];
    let mut at = open + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b if b == quote => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn skip_bracketed(text: &str, open: usize) -> usize {
    let bytes = text.as_bytes();
    let mut at = open + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'\'' | b'"' => at = skip_quoted(text, at),
            b']' => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn unquote(text: &str) -> String {
    let b = text.as_bytes();
    if b.len() < 2 || !matches!(b[0], b'\'' | b'"') || b[b.len() - 1] != b[0] {
        return text.to_owned();
    }
    let inner = &text[1..text.len() - 1];
    if !inner.contains('\\') {
        return inner.to_owned();
    }
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            chars.next().unwrap_or('\\')
        } else {
            c
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remove(html: &str, selector: &str) -> String {
        let mut document = Html::parse_document(html);
        assert!(apply(&mut document, selector), "{selector}");
        document.html()
    }

    #[test]
    fn removes_a_script_by_text() {
        let html =
            "<html><head><script>var admc = 1;</script><script>keep()</script></head></html>";
        let out = remove(html, "script:has-text(admc)");
        assert!(!out.contains("var admc"));
        assert!(out.contains("keep()"));
    }

    #[test]
    fn matches_text_quotes_and_regexes() {
        assert!(
            TextMatcher::parse("'shift'")
                .unwrap()
                .matches("window['shift']")
        );
        assert!(
            TextMatcher::parse("\\'shift\\'")
                .unwrap()
                .matches("window['shift']")
        );
        assert!(TextMatcher::parse("/AdBlock/i").unwrap().matches("adblock"));
        assert!(
            TextMatcher::parse("(window);")
                .unwrap()
                .matches("(window);")
        );
    }

    #[test]
    fn climbs_to_an_ancestor_then_selects() {
        let html = "<html><head><meta name='template' content='x'><script src='https://ads/x.js'></script></head></html>";
        let out = remove(
            html,
            "html > head > meta[name=\"template\"]:upward(1) > script[src*=\"ads\"]",
        );
        assert!(!out.contains("ads/x.js"));
    }

    #[test]
    fn applies_a_selector_to_template_content() {
        let html = "<html><body><template><script src='page-kit.io/x.js'></script></template></body></html>";
        let out = remove(html, "template:content(script[src*=\"page-kit.io\"])");
        assert!(!out.contains("page-kit.io"));
    }

    #[test]
    fn keeps_nodes_a_not_selector_rejects() {
        let html = "<html><head><script src='pwt.js'></script></head></html>";
        let mut document = Html::parse_document(html);
        assert!(!apply(
            &mut document,
            "link[rel=\"canonical\"]:not([href^=\"https://x/\"]) ~ script"
        ));
    }

    #[test]
    fn exceptions_cancel_the_same_selector() {
        let rules = HtmlRules::new(vec![
            HtmlSpec::parse("example.com##^script:has-text(ad)").unwrap(),
            HtmlSpec::parse("example.com#@#^script:has-text(ad)").unwrap(),
        ]);
        let mut document = Html::parse_document("<script>ad</script>");
        assert!(!filter(&mut document, &rules.for_host("example.com")));
    }

    #[test]
    fn finds_rules_by_host_entity_regex_and_negation() {
        let rules = HtmlRules::new(vec![
            HtmlSpec::parse("example.com,~skip.example.com##^a").unwrap(),
            HtmlSpec::parse("entity.*##^b").unwrap(),
            HtmlSpec::parse(r"/(\d{0,1})?print(\d{1,2})?\.[a-z]{3,7}/##^c").unwrap(),
            HtmlSpec::parse("#@#^d").unwrap(),
        ]);
        assert!(rules.applies("www.example.com"));
        assert!(!rules.applies("skip.example.com"));
        assert!(rules.applies("www.entity.co.uk"));
        assert!(rules.applies("7print12.com"));
        assert!(!rules.applies("elsewhere.org"));
        assert_eq!(rules.for_host("elsewhere.org").len(), 1);
    }

    #[test]
    fn text_literals_are_case_sensitive_as_in_ubo() {
        assert!(TextMatcher::parse("AdBlock").unwrap().matches("AdBlock"));
        assert!(!TextMatcher::parse("AdBlock").unwrap().matches("adblock"));
    }
}
