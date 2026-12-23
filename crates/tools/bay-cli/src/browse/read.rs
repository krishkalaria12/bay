//! Fast multi-tier page reading (`read --fast|--scroll|--data`, `read-urls`, `query`, `form`,
//! `links`) with DNS-pinned SSRF protection on direct HTTP markdown probes and secret masking on
//! form dumps.

use std::net::{IpAddr, ToSocketAddrs};
use std::time::Duration;

use serde_json::{Value, json};
use url::Url;

use super::cdp::{BrowseError, WarmCdp};
use super::locators::element_expression;
use super::render::{wants_boundaries, wrap_untrusted_content};
use super::state::SessionState;

pub const MAX_READ_URLS: usize = 50;

/// Checks that an IP address is globally routable (not loopback, private RFC1918, link-local,
/// multicast, unspecified, or IPv6 ULA/link-local) to prevent SSRF during `read --fast` probes.
pub fn is_safe_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_loopback()
                && !v4.is_private()
                && !v4.is_link_local()
                && !v4.is_multicast()
                && !v4.is_broadcast()
                && !v4.is_unspecified()
                && !v4.is_documentation()
                && !(v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64) // CGNAT 100.64/10
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_safe_public_ip(IpAddr::V4(mapped));
            }
            let seg0 = v6.segments()[0];
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && (seg0 & 0xfe00) != 0xfc00 // fc00::/7 ULA
                && (seg0 & 0xffc0) != 0xfe80 // fe80::/10 link-local
        }
    }
}

/// Resolves DNS for `url` and pins the resolved socket address only if every resolved IP is public.
pub fn verify_ssrf_safe_url(raw_url: &str) -> Result<(Url, std::net::SocketAddr), String> {
    let parsed = Url::parse(raw_url).map_err(|e| format!("invalid URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("only http and https URLs are eligible for fast probes".to_owned());
    }
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "URL has no host".to_owned())?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs: Vec<std::net::SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS resolution failed: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err("DNS returned no addresses".to_owned());
    }
    if !addrs.iter().all(|a| is_safe_public_ip(a.ip())) {
        return Err("blocked non-public IP address (SSRF guard)".to_owned());
    }
    Ok((parsed, addrs[0]))
}

/// Probes `Accept: text/markdown`, `.md` sibling, and `/llms.txt` using DNS-pinned HTTP with
/// redirects disabled so a server cannot redirect into internal networks.
async fn try_fast_markdown_probe(page_url: &str) -> Option<(String, String)> {
    let (parsed, pinned_addr) = verify_ssrf_safe_url(page_url).ok()?;
    let host = parsed.host_str()?.to_owned();

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(&host, pinned_addr)
        .timeout(Duration::from_millis(1200))
        .build()
        .ok()?;

    // Tier 1: Accept: text/markdown on the URL itself.
    if let Ok(resp) = client
        .get(parsed.as_str())
        .header("Accept", "text/markdown, text/plain;q=0.8")
        .send()
        .await
        && resp.status().is_success()
    {
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if (ctype.contains("text/markdown") || ctype.contains("text/plain"))
            && let Ok(text) = resp.text().await
            && !text.trim().is_empty()
        {
            return Some(("accept_markdown".to_owned(), text));
        }
    }

    // Tier 2: `.md` sibling URL (common for Mintlify/Docusaurus/Astro docs sites).
    let path = parsed.path().trim_end_matches('/');
    if !path.is_empty() && !path.ends_with(".md") {
        let mut md_url = parsed.clone();
        md_url.set_path(&format!("{path}.md"));
        if let Ok(resp) = client.get(md_url.as_str()).send().await
            && resp.status().is_success()
            && let Ok(text) = resp.text().await
            && !text.trim().is_empty()
            && !text.trim_start().starts_with("<!DOCTYPE")
            && !text.trim_start().starts_with("<html")
        {
            return Some(("md_sibling".to_owned(), text));
        }
    }

    None
}

/// JavaScript for `pageText(document)`: the main content as Markdown, one block to a line. Works on a page that is
/// showing and on one only parsed, which has no layout to read line breaks from.
const PAGE_TEXT: &str = r#"
const pageText = (doc) => {
  const skipped = new Set(['SCRIPT','STYLE','NOSCRIPT','TEMPLATE','NAV','ASIDE','FOOTER','IFRAME','SELECT']);
  const blocks = new Set(['P','DIV','SECTION','ARTICLE','MAIN','HEADER','UL','OL','DL','DT','DD','TABLE','TR','FORM','FIELDSET','FIGURE','FIGCAPTION','BLOCKQUOTE','ADDRESS','DETAILS','SUMMARY','HR']);
  const apart = new Set(['BUTTON','LABEL','INPUT','TEXTAREA','IMG']);
  const view = doc.defaultView;
  const lines = [];
  let line = '';
  const endLine = () => {
    const text = line.replace(/\s+/g, ' ').trim();
    if (text) lines.push(text);
    line = '';
  };
  const walkChildren = (node, depth) => {
    for (const child of (node.shadowRoot || node).childNodes) walk(child, depth);
  };
  const walk = (node, depth) => {
    if (node.nodeType === 3) line += node.data;
    if (node.nodeType !== 1) return;
    const tag = node.tagName.toUpperCase();
    if (skipped.has(tag) || tag === 'SVG') return;
    if (node.hidden || view?.getComputedStyle(node).display === 'none') return;
    if (tag === 'BR') return endLine();
    if (tag === 'SLOT') return (node.assignedNodes().length ? node.assignedNodes() : [...node.childNodes]).forEach((child) => walk(child, depth));
    if (tag === 'PRE') {
      endLine();
      const code = node.textContent.trimEnd();
      if (code.trim()) lines.push('```\n' + code + '\n```');
      return;
    }
    if (/^H[1-6]$/.test(tag)) {
      endLine();
      line = '#'.repeat(Number(tag[1])) + ' ';
      walkChildren(node, depth);
      if (/^#+\s*$/.test(line)) line = '';
      return endLine();
    }
    if (tag === 'LI') {
      endLine();
      const first = lines.length;
      walkChildren(node, depth + 1);
      endLine();
      if (lines.length > first) lines[first] = '  '.repeat(depth) + '- ' + lines[first].trimStart();
      return;
    }
    if (tag === 'TD' || tag === 'TH') {
      if (line.trim()) line += ' | ';
      return walkChildren(node, depth);
    }
    if (blocks.has(tag)) {
      const inCell = tag !== 'TABLE' && tag !== 'TR' && node.parentElement?.closest('td,th');
      if (inCell) line += ' ';
      else endLine();
      walkChildren(node, depth);
      if (inCell) line += ' ';
      else endLine();
      return;
    }
    if (apart.has(tag)) line += ' ';
    walkChildren(node, depth);
    if (apart.has(tag)) line += ' ';
  };
  const root = doc.querySelector('main,article,[role="main"]') || doc.body;
  if (root) walk(root, 0);
  endLine();
  return lines.join('\n');
};
"#;

/// Multi-tier page reading (`read --fast|--scroll|--data`).
pub async fn cmd_read(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let fast = params.get("fast").and_then(Value::as_bool).unwrap_or(false);
    let scroll = params
        .get("scroll")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let data_mode = params.get("data").and_then(Value::as_bool).unwrap_or(false);
    let boundaries = wants_boundaries(params);
    let max_chars = params
        .get("maxChars")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(500, 120_000))
        .unwrap_or(24_000);

    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let eval_in = |expr: String| {
        let mut ep = json!({ "expression": expr, "returnByValue": true, "awaitPromise": true });
        if let Some(ctx) = world_id {
            ep["contextId"] = json!(ctx);
        }
        ep
    };

    let page_url = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_in("location.href".to_owned()),
            Some(&session),
            false,
            5_000,
        )
        .await?
        .pointer("/result/value")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    // 1. `--data`: extract embedded JSON (`__NEXT_DATA__`, JSON-LD, application/json scripts).
    if data_mode {
        let expr = r#"(() => {
  const out = {};
  const nextEl = document.getElementById('__NEXT_DATA__');
  if (nextEl && nextEl.textContent) {
    try { out.nextData = JSON.parse(nextEl.textContent); } catch {}
  }
  const ld = [];
  for (const s of document.querySelectorAll('script[type="application/ld+json"]')) {
    try { ld.push(JSON.parse(s.textContent || '')); } catch {}
  }
  if (ld.length) out.jsonLd = ld;
  const embedded = [];
  for (const s of document.querySelectorAll('script[type="application/json"]')) {
    if (s.id === '__NEXT_DATA__') continue;
    try { embedded.push({ id: s.id || null, data: JSON.parse(s.textContent || '') }); } catch {}
  }
  if (embedded.length) out.scripts = embedded;
  return out;
})()"#;
        let data = cdp
            .cdp_call(
                state,
                "Runtime.evaluate",
                &eval_in(expr.to_owned()),
                Some(&session),
                false,
                10_000,
            )
            .await?
            .pointer("/result/value")
            .cloned()
            .unwrap_or_else(|| json!({}));
        return Ok(json!({
            "targetId": target_id,
            "url": page_url,
            "method": "embedded_data",
            "data": data,
        }));
    }

    // 2. `--fast`: try DNS-pinned markdown/llms.txt probes before falling back to Readability DOM.
    if fast && let Some((method, md)) = try_fast_markdown_probe(&page_url).await {
        let truncated: String = md.chars().take(max_chars).collect();
        let text = wrap_untrusted_content(&truncated, &page_url, boundaries);
        return Ok(json!({
            "targetId": target_id,
            "url": page_url,
            "method": method,
            "chars": truncated.len(),
            "text": text,
        }));
    }

    // 3. `--scroll`: harvest virtualized scrolling lists across incremental scroll steps.
    if scroll {
        let steps = params
            .get("steps")
            .and_then(Value::as_u64)
            .unwrap_or(6)
            .min(20);
        let expr = format!(
            r#"(async () => {{
  const seen = new Set();
  const items = [];
  const collect = () => {{
    for (const el of document.querySelectorAll('article,li,[role="listitem"],[role="row"],tr,p,h1,h2,h3')) {{
      const t = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
      if (t.length >= 4 && !seen.has(t)) {{ seen.add(t); items.push(t); }}
    }}
  }};
  collect();
  const h = Math.max(window.innerHeight || 800, 400);
  for (let i = 0; i < {steps}; i++) {{
    window.scrollBy(0, h);
    await new Promise(r => setTimeout(r, 120));
    collect();
  }}
  return items.join('\n');
}})()"#
        );
        let raw = cdp
            .cdp_call(
                state,
                "Runtime.evaluate",
                &eval_in(expr),
                Some(&session),
                false,
                20_000,
            )
            .await?
            .pointer("/result/value")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let truncated: String = raw.chars().take(max_chars).collect();
        let text = wrap_untrusted_content(&truncated, &page_url, boundaries);
        return Ok(json!({
            "targetId": target_id,
            "url": page_url,
            "method": "scroll_harvest",
            "chars": truncated.len(),
            "text": text,
        }));
    }

    // 4. The main content of the page, from the isolated world.
    let raw = cdp
        .eval_in_tab(
            state,
            target_id,
            &format!("(() => {{ {PAGE_TEXT}\nreturn pageText(document); }})()"),
            true,
            false,
            15_000,
        )
        .await?
        .as_str()
        .unwrap_or("")
        .to_owned();
    let truncated: String = raw.chars().take(max_chars).collect();
    let text = wrap_untrusted_content(&truncated, &page_url, boundaries);
    Ok(json!({
        "targetId": target_id,
        "url": page_url,
        "method": "readability",
        "chars": truncated.len(),
        "text": text,
    }))
}

/// Fetches up to 50 same-origin pages in parallel inside the session tab using the tab's logged-in
/// cookies without navigating the tab (`bay browse read-urls`).
pub async fn cmd_read_urls(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let Some(arr) = params.get("urls").and_then(Value::as_array) else {
        return Err(BrowseError::bad_request(
            "read-urls requires a 'urls' array.",
        ));
    };
    let urls: Vec<String> = arr
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .take(MAX_READ_URLS)
        .collect();
    if urls.is_empty() {
        return Err(BrowseError::bad_request(
            "read-urls requires at least one URL.",
        ));
    }
    let max_chars = params
        .get("maxChars")
        .and_then(Value::as_u64)
        .unwrap_or(6_000)
        .min(50_000);
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let urls_json = serde_json::to_string(&urls).unwrap_or_else(|_| "[]".into());
    let expr = format!(
        r#"(async () => {{
  {PAGE_TEXT}
  const urls = {urls_json};
  const limit = {max_chars};
  const origin = location.origin;
  const parser = new DOMParser();
  const tasks = urls.map(async (raw) => {{
    try {{
      const resolved = new URL(raw, location.href);
      if (origin !== 'null' && resolved.origin !== origin) {{
        return {{ url: raw, ok: false, error: 'cross_origin_refused' }};
      }}
      const res = await fetch(resolved.href, {{ credentials: 'same-origin' }});
      const ct = (res.headers.get('content-type') || '').toLowerCase();
      const body = await res.text();
      if (ct.includes('application/json')) {{
        return {{ url: resolved.href, ok: res.ok, status: res.status, kind: 'json', text: body.slice(0, limit) }};
      }}
      const doc = parser.parseFromString(body, 'text/html');
      const text = pageText(doc).slice(0, limit);
      return {{ url: resolved.href, ok: res.ok, status: res.status, title: doc.title || '', text }};
    }} catch (err) {{
      return {{ url: raw, ok: false, error: String(err) }};
    }}
  }});
  return await Promise.all(tasks);
}})()"#
    );
    let mut ep = json!({ "expression": expr, "returnByValue": true, "awaitPromise": true });
    if let Some(ctx) = world_id {
        ep["contextId"] = json!(ctx);
    }
    let mut pages = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            30_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!([]));
    for page in pages.as_array_mut().into_iter().flatten() {
        let url = page["url"].as_str().unwrap_or("").to_owned();
        if let Some(text) = page["text"].as_str() {
            page["text"] = json!(wrap_untrusted_content(text, &url, wants_boundaries(params)));
        }
    }
    Ok(json!({ "targetId": target_id, "pages": pages }))
}

/// Reads one property of the page or of the element a locator matches (`bay browse get`).
pub async fn cmd_get(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let read = property_read(cdp, state, target_id, params).await?;
    let result = cdp
        .eval_in_tab(state, target_id, &read.expression, true, false, 15_000)
        .await?;
    let value = read.value(result)?;
    Ok(json!({ "targetId": target_id, "what": params.get("what"), "value": value }))
}

/// The JavaScript behind a `get`, and how to read its result.
pub struct PropertyRead {
    pub expression: String,
    /// Set when the read is of an element. The expression then gives `[value]`, or `null` when nothing matches, so an
    /// element whose value is `null` isn't taken for a missing one.
    locator: Option<String>,
}

impl PropertyRead {
    /// A read of the page itself, which is always there.
    pub fn of_page(expression: &str) -> Self {
        Self {
            expression: expression.to_owned(),
            locator: None,
        }
    }

    /// The property in what the expression gave.
    pub fn value(&self, result: Value) -> Result<Value, BrowseError> {
        let Some(locator) = &self.locator else {
            return Ok(result);
        };
        match result {
            Value::Array(mut found) if !found.is_empty() => Ok(found.swap_remove(0)),
            _ => Err(BrowseError::new(
                "not_found",
                format!("No element matched locator '{locator}'."),
            )),
        }
    }
}

/// Prepares a `get` to run in the page.
pub async fn property_read(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<PropertyRead, BrowseError> {
    let text = |name| {
        params
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    };
    let what =
        text("what").ok_or_else(|| BrowseError::bad_request("Parameter 'what' is required."))?;
    let selector = text("selector");
    let of_element = match what {
        "title" => return Ok(PropertyRead::of_page("document.title")),
        "url" => return Ok(PropertyRead::of_page("location.href")),
        "text" if selector.is_none() => {
            return Ok(PropertyRead::of_page(
                "document.body ? document.body.innerText : ''",
            ));
        }
        "html" if selector.is_none() => {
            return Ok(PropertyRead::of_page(
                "document.documentElement ? document.documentElement.outerHTML : ''",
            ));
        }
        "text" => "el.innerText ?? el.textContent ?? ''".to_owned(),
        "html" => "el.outerHTML".to_owned(),
        "value" => "el.value ?? null".to_owned(),
        "attr" => {
            let name = text("attr")
                .ok_or_else(|| BrowseError::bad_request("Parameter 'attr' is required."))?;
            format!("el.getAttribute({})", json!(name))
        }
        "rect" => {
            "(({ x, y, width, height }) => ({ x, y, width, height }))(el.getBoundingClientRect())"
                .to_owned()
        }
        other => {
            return Err(BrowseError::bad_request(format!(
                "Unknown `get` property '{other}' (use title, url, text, html, value, attr, or rect)."
            )));
        }
    };
    let selector = selector
        .ok_or_else(|| BrowseError::bad_request(format!("`get {what}` requires a locator.")))?;
    let element = element_expression(cdp, state, target_id, selector).await?;
    Ok(PropertyRead {
        expression: format!(
            "(() => {{ const el = {element}; return el ? [{of_element}] : null; }})()"
        ),
        locator: Some(selector.to_owned()),
    })
}

/// Structured selector query (`bay browse query <selector> [--fields a=sel,b=sel]`).
pub async fn cmd_query(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let selector = params
        .get("selector")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BrowseError::bad_request("query requires a CSS selector."))?;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .min(1000);
    let fields = params.get("fields").cloned().unwrap_or(Value::Null);
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let sel_json = serde_json::to_string(selector).unwrap_or_default();
    let fields_json = serde_json::to_string(&fields).unwrap_or_else(|_| "null".into());
    let expr = format!(
        r#"(() => {{
  const els = [...document.querySelectorAll({sel_json})].slice(0, {limit});
  const fields = {fields_json};
  return els.map((el, index) => {{
    if (fields && typeof fields === 'object' && !Array.isArray(fields)) {{
      const row = {{ index }};
      for (const [k, fSel] of Object.entries(fields)) {{
        const sub = fSel === '.' ? el : el.querySelector(String(fSel));
        row[k] = sub ? (sub.innerText || sub.textContent || sub.getAttribute('href') || '').trim() : null;
      }}
      return row;
    }}
    return {{
      index,
      tag: el.tagName.toLowerCase(),
      text: (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 300),
      href: el.getAttribute('href') || null,
    }};
  }});
}})()"#
    );
    let mut ep = json!({ "expression": expr, "returnByValue": true });
    if let Some(ctx) = world_id {
        ep["contextId"] = json!(ctx);
    }
    let rows = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            15_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!([]));
    Ok(json!({ "targetId": target_id, "selector": selector, "rows": rows }))
}

/// Dumps all visible form fields with passwords/secrets masked as `"***"`.
pub async fn cmd_form(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
) -> Result<Value, BrowseError> {
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let expr = r#"(() => {
  const secretRe = /pass|pwd|secret|token|cvv|cvc|card|cc-|ssn/i;
  return [...document.querySelectorAll('input,textarea,select')].map((el, index) => {
    const tag = el.tagName.toLowerCase();
    const type = (el.type || tag).toLowerCase();
    const name = el.getAttribute('name') || '';
    const id = el.id || '';
    let label = el.getAttribute('aria-label') || '';
    if (!label && id) {
      const l = document.querySelector(`label[for="${CSS.escape(id)}"]`);
      if (l) label = (l.textContent || '').trim();
    }
    if (!label && el.closest('label')) label = (el.closest('label').textContent || '').trim();
    const isSecret = type === 'password' || secretRe.test(name) || secretRe.test(id) || secretRe.test(label);
    const rawVal = 'value' in el ? String(el.value ?? '') : '';
    const value = isSecret && rawVal.length > 0 ? '***' : rawVal;
    const options = tag === 'select' ? [...el.options].map(o => ({ value: o.value, text: o.text.trim(), selected: o.selected })) : undefined;
    return {
      index,
      tag,
      type,
      name,
      id,
      label,
      placeholder: el.getAttribute('placeholder') || '',
      required: Boolean(el.required),
      disabled: Boolean(el.disabled),
      checked: (type === 'checkbox' || type === 'radio') ? Boolean(el.checked) : undefined,
      secret: isSecret,
      value,
      options
    };
  });
})()"#;
    let mut ep = json!({ "expression": expr, "returnByValue": true });
    if let Some(ctx) = world_id {
        ep["contextId"] = json!(ctx);
    }
    let fields = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!([]));
    Ok(json!({ "targetId": target_id, "fields": fields }))
}

/// The page's distinct links with their texts.
pub const LINKS_EXPRESSION: &str = r#"(() => {
  const seen = new Set();
  const out = [];
  for (const a of document.querySelectorAll('a[href]')) {
    const href = a.href;
    if (!href || seen.has(href)) continue;
    seen.add(href);
    out.push({
      text: (a.innerText || a.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 140),
      href
    });
    if (out.length >= 300) break;
  }
  return out;
})()"#;

/// Extracts normalized links from the active page.
pub async fn cmd_links(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
) -> Result<Value, BrowseError> {
    let links = cdp
        .eval_in_tab(state, target_id, LINKS_EXPRESSION, true, false, 10_000)
        .await?;
    Ok(json!({ "targetId": target_id, "links": links }))
}
