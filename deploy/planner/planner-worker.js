import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
import { releaseRevision } from "./planner-release-revision.js";

import { grantStoreHost, grantStoreRequest, removeExpiredGrants } from "./planner-grant-store.mjs";

const origin = "https://planner.crate.social";
const port = 8082;
const idle = 10 * 60 * 1000;
const publicPaths = new Set([
  "/", "/weekly", "/weekly/sign-in", "/weekly/sign-out", "/weekly/setup",
  "/weekly/manifest.webmanifest", "/mcp", "/healthz",
  "/favicon.ico", "/favicon.svg", "/apple-touch-icon.png", "/og-image.png",
  "/.well-known/security.txt", "/security.txt",
  "/llms.txt", "/.well-known/oauth-protected-resource", "/.well-known/oauth-protected-resource/mcp", "/.well-known/oauth-authorization-server",
  "/.well-known/muse-client.json",
  "/oauth/atproto/client-metadata.json", "/oauth/atproto/weekly-setup-metadata.json", "/oauth/atproto/weekly-browser-metadata.json",
  "/oauth/atproto/callback", "/oauth/authorize", "/oauth/consent", "/oauth/token", "/oauth/revoke", "/oauth/register",
]);
const assets = new Set([
  "weekly.css", "weekly.js", "logo.svg", "icon-192.png", "icon-512.png", "icon-maskable-512.png",
  "fraunces.woff2", "plus-jakarta-sans.woff2",
]);

const workspaceAssets = new Set(["logo.svg", "fraunces.woff2", "plus-jakarta-sans.woff2", "calendar.css", "calendar.js", "tasks.js", "tasks.css", "notes.js", "notes.css", "markdown-it.js", "header.css", "header.js"]);

const workspacePaths = new Set([
  "/planner", "/planner/sign-in", "/planner/sign-out",
  "/home", "/today", "/plan", "/review", "/realign",
  "/oauth/atproto/planner-client-metadata.json",
  "/planner/api/daily", "/planner/api/routine", "/planner/api/plan",
  "/planner/api/review", "/planner/api/review/compass", "/planner/api/review/goal",
  "/realign/api", "/realign/api/finish", "/realign/api/weekly-review",
]);

function workspacePath(path) {
  return workspacePaths.has(path)
    || /^\/planner\/api\/(daily|plan|review|home)(\/[A-Za-z0-9-]+){1,3}$/.test(path)
    || /^\/realign\/api\/weekly-review\/[0-9]{4}-W[0-9]{2}$/.test(path)
    || (path.startsWith("/planner/assets/") && workspaceAssets.has(path.slice("/planner/assets/".length)));
}

const containerName = "weekly-production";

export class PlannerGrantBridge extends WorkerEntrypoint {
  fetch(request) {
    return this.env.PLANNER.getByName(containerName).grantStore(request);
  }
}

export class PlannerContainer extends DurableObject {
  starting;

  constructor(ctx, env) {
    super(ctx, env);
    if (ctx.container?.running) {
      void ctx.blockConcurrencyWhile(() => ctx.container.setInactivityTimeout(idle));
    }
  }

  async fetch(request) {
    this.starting ??= this.ready().finally(() => { this.starting = undefined; });
    try {
      await this.starting;
      const url = new URL(request.url);
      url.protocol = "http:";
      const forwarded = new Request(url, request);
      // The request URL preserves the exact public hostname for MCP validation.
      forwarded.headers.delete("host");
      return await this.ctx.container.getTcpPort(port).fetch(forwarded);
    } catch {
      return new Response("Planner is starting. Try again shortly.", {
        status: 503,
        headers: { "Cache-Control": "no-store", "Retry-After": "5" },
      });
    }
  }

  grantStore(request) {
    if (!this.env.PLANNER_MCP_GRANT_KEY && !this.env.PLANNER_WORKSPACE_SESSION_KEY) {
      return new Response(null, { status: 503 });
    }
    return grantStoreRequest(this.ctx.storage, request);
  }

  alarm() {
    return removeExpiredGrants(this.ctx.storage);
  }

  async ready() {
    const container = this.ctx.container;
    const image = container.images.base;
    if (container.running && (await container.inspect())?.image !== image) {
      await container.destroy();
    }
    if (!container.running) {
      const prefix = "SPACE_MCP_WEEKLY_RELEASE_";
      const { PLANNER_SIGNING_JWK } = this.env;
      if (!PLANNER_SIGNING_JWK || !this.env[prefix + "CLIENT_SECRET"]) {
        throw new Error("Missing Planner secrets");
      }
      const env = { PLANNER_SIGNING_JWK };
      for (const setting of ["CLIENT_SECRET", "RESOURCE", "LOGIN_PDS", "OPERATOR_DID",
        "CLIENT_ID", "SPACE_KEY", "BIND", "OPEN_SIGNUP", "ALLOWED_DIDS", "ENABLE_RHYTHMS", "ENABLE_FULL_MCP"]) {
        if (typeof this.env[prefix + setting] === "string") {
          env[prefix + setting] = this.env[prefix + setting];
        }
      }
      if (this.env.PLANNER_MCP_GRANT_KEY || this.env.PLANNER_WORKSPACE_SESSION_KEY) {
        await container.interceptOutboundHttp(grantStoreHost, this.ctx.exports.PlannerGrantBridge);
      }
      if (this.env.PLANNER_MCP_GRANT_KEY) env.PLANNER_MCP_GRANT_KEY = this.env.PLANNER_MCP_GRANT_KEY;
      if (this.env.PLANNER_WORKSPACE_SESSION_KEY) {
        env.PLANNER_WORKSPACE_SESSION_KEY = this.env.PLANNER_WORKSPACE_SESSION_KEY;
      }
      container.start({ image, instance: "lite", enableInternet: true, env });
    }
    await container.setInactivityTimeout(idle);
    const backend = container.getTcpPort(port);
    for (let attempt = 0; attempt < 45; attempt++) {
      try {
        const response = await backend.fetch("http://container/healthz", {
          signal: AbortSignal.timeout(1000),
        });
        await response.body?.cancel();
        if (response.status === 204) return;
      } catch {
        // Retry readiness only. Never retry a user's write.
      }
      await scheduler.wait(200);
    }
    throw new Error("Planner container did not become ready");
  }
}

const routes = {
  async fetch(request, env) {
    const url = new URL(request.url);
    const enabledWorkspace = env.SPACE_MCP_WEEKLY_RELEASE_ENABLE_RHYTHMS === "true"
      && workspacePath(url.pathname);
    if (url.origin !== origin || (!publicPaths.has(url.pathname) && !enabledWorkspace &&
        !(url.pathname.startsWith("/weekly/assets/") && assets.has(url.pathname.slice(15))))) {
      return new Response("Not found", { status: 404 });
    }
    const forwarded = new Request(request);
    const address = request.headers.get("cf-connecting-ip");
    forwarded.headers.delete("cf-connecting-ip");
    if (address && address.length <= 64) forwarded.headers.set("cf-connecting-ip", address);
    const response = await env.PLANNER.getByName(containerName).fetch(forwarded);
    if (url.pathname === "/healthz" && response.status === 204) {
      const headers = new Headers(response.headers);
      headers.set("X-Planner-Revision", releaseRevision);
      headers.set("Cache-Control", "no-store");
      return new Response(null, { status: 204, headers });
    }
    return response;
  },
};

export default {
  async fetch(request, env) {
    const response = await routes.fetch(request, env);
    const secured = new Response(response.body, response);
    secured.headers.set("Strict-Transport-Security", "max-age=31536000");
    secured.headers.set("X-Content-Type-Options", "nosniff");
    if (!secured.headers.has("Referrer-Policy")) {
      secured.headers.set("Referrer-Policy", "no-referrer");
    }
    return secured;
  },
};
