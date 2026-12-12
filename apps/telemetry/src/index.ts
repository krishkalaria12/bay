import type { Env } from "./env";
import { ingest } from "./ingest";
import { feedback } from "./feedback";
import { dashboard } from "./dashboard";
import { rollup } from "./rollup";

export default {
  async fetch(request: Request, env: Env) {
    const path = new URL(request.url).pathname;
    if (path === "/dash" || path.startsWith("/dash/")) return dashboard(request, env);
    const reports = path === "/api/feedback" || path.startsWith("/api/feedback/");
    if (!reports && path !== "/otel/v1/logs") return new Response(null, { status: 404 });
    const key = request.headers.get("X-Bay-Key") ?? "";
    const source = /^(bay-(?:desktop|ios|android|cli|site))-v1$/.exec(key)?.[1];
    if (!source || (reports && source === "bay-site")) return Response.json({ error: "forbidden", message: "Unknown app key." }, { status: 403 });
    // The network address is used only by the platform limiter, never logged or persisted.
    const { success } = await env.LIMITER.limit({ key: request.headers.get("CF-Connecting-IP") ?? "local" });
    if (!success) return Response.json({ error: "rate_limited", message: "Try again later." }, { status: 429, headers: { "Retry-After": "10" } });
    return reports ? feedback(request, env) : ingest(request, env.DB, source);
  },
  async scheduled(controller: ScheduledController, env: Env) {
    await rollup(env.DB, controller.scheduledTime);
  },
} satisfies ExportedHandler<Env>;
