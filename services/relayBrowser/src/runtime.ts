import type { Request, RequestHandler } from "express";
import { createIdentityHttp } from "@coda/identity/express";
import type { IdentitySession } from "@coda/identity/types";
import { createRelayDatabase } from "./database";
import { createRelayIdentity } from "./identity";
import { createBrowserRelay } from "./relay";
import { createWorkbenchSettings } from "./settings";

const publicPaths = new Set([
  "GET /cloud/auth/login", "GET /cloud/auth/callback", "POST /cloud/auth/commit",
  "POST /cloud/auth/logout", "POST /relay/renew",
]);

export async function initialize(dataDirectory: string) {
  const origin = process.env.CODA_CLOUD_ORIGIN?.trim() ?? "";
  const database = await createRelayDatabase(dataDirectory, process.env.CODA_CLOUD_SECRET ?? "");
  try {
    const identity = createRelayIdentity(database.identityStore, origin);
    const http = createIdentityHttp(identity, origin);
    const relay = createBrowserRelay(identity, database.consumeEnter, process.env.CODA_RELAY_TICKET_SECRET ?? "", origin);
    const workbenchSettings = createWorkbenchSettings(database);
    const middleware: RequestHandler = async (req, res, next) => {
      http.assertHost(req);
      res.set({ "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer" });
      const write = req.method !== "GET" && req.method !== "HEAD";
      if (write) http.assertOrigin(req);
      if (publicPaths.has(req.method + " " + req.path)) return next();
      if (req.get("sec-fetch-site") === "cross-site") throw Object.assign(new Error("页面来源无效"), { status: 403 });
      const session = await identity.authenticate(http.readToken(req), {
        requireIntrospect: write || req.path === "/relay/open",
      });
      const expected = req.get("x-coda-user");
      const tenant = req.get("x-coda-tenant");
      const mismatch = expected !== session.userId || tenant !== session.profile.tenant;
      if (req.path !== "/cloud/auth/me" && (write || expected !== undefined || tenant !== undefined) && mismatch) {
        res.set("x-coda-identity", "mismatch");
        throw Object.assign(new Error("页面登录身份已变化，请刷新后再操作"), { status: 409 });
      }
      res.locals.identity = session;
      next();
    };
    return { identity, http, relay, workbenchSettings, middleware, close: database.close };
  } catch (cause) {
    database.close();
    throw cause;
  }
}

export function runtimeFor(req: Request): Awaited<ReturnType<typeof initialize>> {
  return req.app.locals.relayRuntime;
}

export function sessionFor(req: Request): IdentitySession {
  const session = req.res?.locals.identity;
  if (!session) throw Object.assign(new Error("请先登录"), { status: 401 });
  return session;
}
