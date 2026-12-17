// Run once per main-frame document in Bay's isolated world. Only the final, small description
// crosses the bridge. Fetch rejects redirects, cross-origin requests and credentials.
(async () => {
  const url = location.href;
  if (location.protocol !== "https:" || window !== top || window.__baySiteSearch === url) return;
  const link = document.head?.querySelector('link[rel~="search" i][type="application/opensearchdescription+xml" i][href]');
  if (!link || !link.href || link.href.length > 2048) return;
  const source = new URL(link.href);
  if (source.origin !== location.origin || source.protocol !== "https:" || source.username || source.password) return;
  window.__baySiteSearch = url;
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 2500);
  const limit = 32768;
  try {
    const response = await fetch(source.href, {
      credentials: "omit",
      mode: "same-origin",
      redirect: "error",
      referrerPolicy: "no-referrer",
      signal: controller.signal,
    });
    if (!response.ok || !response.body || Number(response.headers.get("Content-Length")) > limit) return;
    const reader = response.body.getReader();
    const bytes = new Uint8Array(limit);
    let size = 0;
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (size + value.byteLength > limit) return;
      bytes.set(value, size);
      size += value.byteLength;
    }
    const xml = new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(0, size));
    if (/<!(?:DOCTYPE|ENTITY)/i.test(xml) || location.href !== url) return;
    const doc = new DOMParser().parseFromString(xml, "application/xml");
    if (doc.documentElement.localName !== "OpenSearchDescription" || doc.getElementsByTagNameNS("*", "parsererror").length) return;
    const fields = [...doc.documentElement.children];
    const name = fields.find((field) => field.localName === "ShortName")?.textContent?.trim();
    if (!name || name.length > 80) return;
    for (const field of fields) {
      if (field.localName !== "Url" || field.getAttribute("type")?.toLowerCase() !== "text/html") continue;
      if ((field.getAttribute("method") || "GET").toUpperCase() !== "GET") continue;
      let template = field.getAttribute("template");
      if (!template || template.length > 2048) continue;
      // Optional OpenSearch parameters can be omitted. Unsupported required ones fail validation.
      template = template.replace(/\{[\w:.-]+\?\}/g, "");
      if (!template.startsWith(location.origin + "/") || !template.includes("{searchTerms}")) continue;
      if (/[{}]/.test(template.replace("{searchTerms}", "")) || /[%]s|[#\\]/.test(template)) continue;
      return { type: "siteSearch", url, name, template };
    }
  } finally {
    clearTimeout(timeout);
    controller.abort();
  }
})()
  .catch(() => null)
  .then((message) => {
    if (desktopSiteSearch) post("result", JSON.stringify(message || null));
    else if (message) post(message);
  });
