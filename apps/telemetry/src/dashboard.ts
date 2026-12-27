import { download, fileReady } from "./attachments";
import { createRemoteJWKSet, jwtVerify } from "jose";
import type { Env } from "./env";
import { queries } from "./dashboard-queries";
import { page } from "./dashboard-page";

let keySet: { issuer: string; keys: ReturnType<typeof createRemoteJWKSet> } | undefined;
const headers = {
  "Cache-Control": "private, no-store",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
  "Cross-Origin-Resource-Policy": "same-origin",
};
const error = (status: number) => new Response(null, { status, headers });

async function authorized(request: Request, env: Env) {
  const domain = env.ACCESS_TEAM_DOMAIN;
  const token = request.headers.get("Cf-Access-Jwt-Assertion");
  if (!token || !domain || !/^[a-z0-9-]+\.cloudflareaccess\.com$/.test(domain) || !env.ACCESS_AUD) return false;
  const issuer = "https://" + domain;
  if (keySet?.issuer !== issuer) keySet = { issuer, keys: createRemoteJWKSet(new URL("/cdn-cgi/access/certs", issuer)) };
  try {
    const { payload } = await jwtVerify(token, keySet.keys, {
      issuer,
      audience: env.ACCESS_AUD,
      algorithms: ["RS256"],
      requiredClaims: ["exp", "sub", "email"],
    });
    return typeof payload.email === "string" && !!payload.email;
  } catch {
    return false;
  }
}

export async function dashboard(request: Request, env: Env): Promise<Response> {
  if (!(await authorized(request, env))) return error(403);
  const url = new URL(request.url);
  if (request.method !== "GET") return error(405);
  if (url.pathname === "/dash" || url.pathname === "/dash/") {
    const nonce = crypto.randomUUID();
    return new Response(page(nonce), {
      headers: {
        ...headers,
        "Content-Type": "text/html; charset=utf-8",
        "Content-Security-Policy": `default-src 'none'; script-src 'nonce-${nonce}'; connect-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`,
      },
    });
  }
  const file = /^\/dash\/files\/(FB-[A-F0-9]{16})\/([a-zA-Z0-9][a-zA-Z0-9_.-]{0,79})$/.exec(url.pathname);
  if (file?.[1] && file[2]) {
    const [, id, name] = file;
    const bytes = await env.DB.prepare(`SELECT a.value->>'$.bytes' AS bytes FROM feedback f,json_each(f.attachments) a
      WHERE f.id=? AND f.completed_at > ? AND a.value->>'$.name'=?`)
      .bind(id, Date.now() - 180 * 86400000, name)
      .first<number>("bytes");
    if (!bytes || !(await fileReady(env.DB, id, { name, bytes }))) return error(404);
    return new Response(download(env.DB, id, name, bytes), {
      headers: {
        ...headers,
        "Content-Type": "application/octet-stream",
        "Content-Disposition": `attachment; filename="${name}"`,
        "Content-Security-Policy": "sandbox",
      },
    });
  }
  const name = /^\/dash\/api\/([a-z]+)$/.exec(url.pathname)?.[1];
  if (!name || !Object.hasOwn(queries, name)) return error(404);
  let query = env.DB.prepare(queries[name as keyof typeof queries]);
  if (name === "timeline") {
    const id = url.searchParams.get("id");
    if (!id || !/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(id)) return error(400);
    query = query.bind(id);
  }
  try {
    const { results, meta } = await query.all();
    if (name === "capacity") {
      const [capacity] = results;
      if (!capacity) return error(503);
      Object.assign(capacity, { database_mb: Math.ceil(meta.size_after / 1_000_000), limit_mb: 500 });
    }
    return Response.json(results, { headers });
  } catch {
    return error(503);
  }
}
