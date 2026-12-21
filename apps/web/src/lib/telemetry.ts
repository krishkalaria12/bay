/** Only fixed categories cross the wire. A share fragment, unknown route or download URL can contain user data. */
export function pageCategory(path: string) {
  if (/^\/(mac|linux|windows)\/release-notes(\/|$)/.test(path)) return "release_notes";
  switch (path.replace(/\/$/, "")) {
    case "":
      return "home";
    case "/downloads":
      return "downloads";
    case "/privacy":
      return "privacy";
    case "/share":
      return "share";
    case "/switch-from-arc":
      return "switch";
    default:
      return "other";
  }
}

export function downloadPlatform(path: string) {
  if (path === "/download" || path === "/nightly") return "macos";
  if (path.startsWith("/krishkalaria12/bay/releases/download/linux-v")) return "linux";
  // The Linux header link takes the user to the package selector. Count the package click only.
  return undefined;
}

/** Which landing-page demo someone used. Counts only: no position, text or timing. */
export type SiteInteraction = "space_switch" | "tour_slide" | "tour_inspect" | "bench_metric" | "cli_example" | "cli_copy" | "mcp_agent";

type SiteEvent =
  | { event: "site_page_view"; page: ReturnType<typeof pageCategory> }
  | { event: "site_download"; platform: NonNullable<ReturnType<typeof downloadPlatform>> }
  | { event: "site_error"; kind: "script" | "promise" }
  | { event: "site_interaction"; kind: SiteInteraction }
  | { event: "site_vital"; metric: "LCP" | "CLS" | "INP" | "FCP" | "TTFB"; value: number };

export function siteRequest(record: SiteEvent) {
  const attributes = Object.entries({ ...record, uuid: crypto.randomUUID() }).map(([key, value]) => ({
    key,
    value: typeof value === "number" ? { doubleValue: value } : { stringValue: value },
  }));
  const log = { timeUnixNano: String(Date.now()) + "000000", body: { stringValue: record.event }, attributes };
  const resource = {
    attributes: [
      { key: "service.name", value: { stringValue: "bay-site" } },
      { key: "$geoip_disable", value: { boolValue: true } },
      { key: "$environment", value: { stringValue: "production" } },
    ],
  };
  return {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Bay-Key": "bay-site-v1" },
    body: JSON.stringify({ resourceLogs: [{ resource, scopeLogs: [{ scope: { name: "bay.analytics" }, logRecords: [log] }] }] }),
    credentials: "omit" as const,
    referrerPolicy: "no-referrer" as const,
    redirect: "error" as const,
    keepalive: true,
  };
}

export function capture(record: SiteEvent) {
  void fetch("/otel/v1/logs", siteRequest(record)).catch(() => {});
}

/** Count a demo interaction on the production site only, like the page views. */
export function interaction(kind: SiteInteraction) {
  if (import.meta.env.PROD && location.origin === "https://baybrowser.in") capture({ event: "site_interaction", kind });
}
