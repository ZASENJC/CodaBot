import type { Request, Response, RequestHandler } from "express";
import { createIdentityHttp } from "@coda/identity/express";
import { identityTokenHash } from "@coda/identity/service";
import {
  createOidcClient, createOidcRandom, createPkcePair, createSafeOutboundFetch, verifyEs256Jwt,
  type OidcTokenResponse, type TenantId,
} from "@coda/identity/oidc";
import { z } from "zod";
import type { Account, Site } from "../src/types";

export function reject(status: number, message: string): never {
  throw Object.assign(new Error(message), { status });
}

function root(name: string) {
  const value = process.env[name]?.trim();
  if (!value) throw new Error(`请配置 ${name}`);
  const url = new URL(value);
  const local = process.env.NODE_ENV === "development" && ["127.0.0.1", "localhost"].includes(url.hostname);
  if (url.origin !== value || !(url.protocol === "https:" || (local && url.protocol === "http:"))) {
    throw new Error(`${name} 必须为 HTTPS 根地址`);
  }
  return url.origin;
}

export const origin = root("CODA_CLOUD_ORIGIN");
export const gateway = root("CODA_GATEWAY_ORIGIN");
const sso = root("CODA_SSO_ORIGIN");
const issuer = sso + "/oidc";
const clientId = "codaWorkbench";
const clientSecret = process.env.CODA_WORKBENCH_CLIENT_SECRET;
if (!clientSecret || clientSecret.length < 16 || clientSecret !== clientSecret.trim()) {
  throw new Error("请配置工作台机密客户端凭据");
}
const fetchSso = createSafeOutboundFetch([sso], 512 * 1024, { timeoutMs: 15000 });
const oidc = createOidcClient({
  issuer, clientId, clientSecret, redirectUri: origin + "/api/cloud/auth/callback", fetchRequest: fetchSso,
});

const meta = z.object({
  issuer: z.literal(issuer),
  gatewayOrigin: z.literal(gateway),
  sites: z.array(z.object({ tenant: z.enum(["siteA", "siteB"]), label: z.string().trim().min(1).max(128) })),
});
let sitesCache: { until: number; value: Promise<Site[]> } | undefined;
async function loadSites(): Promise<Site[]> {
  const response = await fetchSso(sso + "/api/meta");
  if (!response.ok) reject(503, "账号服务暂时不可用");
  const result = meta.safeParse(await response.json());
  if (!result.success) reject(503, "账号服务与网关配置不一致");
  return [{ tenant: "coda", label: "Coda" }, ...result.data.sites];
}

export function sites() {
  if (!sitesCache || Date.now() >= sitesCache.until) {
    const value = loadSites().catch(cause => {
      if (sitesCache?.value === value) sitesCache = undefined;
      throw cause;
    });
    sitesCache = { until: Date.now() + 60000, value };
  }
  return sitesCache.value;
}

type Flow = {
  state: string;
  nonce: string;
  verifier: string;
  tenant: TenantId;
  expiresAt: number;
};
export type Session = {
  account: Account;
  sid: string;
  expiresAt: number;
  refreshToken: string;
  access?: { token: string; expiresAt: number };
  rotating?: Promise<string>;
  lifetime: AbortController;
};
const flows = new Map<string, Flow>();
const sessions = new Map<string, Session>();

function lookup(token: string) {
  const session = sessions.get(identityTokenHash(token));
  if (!session || session.expiresAt <= Date.now() || session.lifetime.signal.aborted) reject(401, "请重新登录");
  return session;
}

export const http = createIdentityHttp({ authenticate: async token => lookup(token) }, origin);

function endSession(key: string, session: Session) {
  sessions.delete(key);
  session.lifetime.abort();
  return (session.rotating ?? Promise.resolve()).catch(() => {}).then(() => oidc.revoke(session.refreshToken));
}

setInterval(() => {
  const now = Date.now();
  for (const [key, flow] of flows) if (flow.expiresAt <= now) flows.delete(key);
  for (const [key, session] of sessions) {
    if (session.expiresAt <= now || session.lifetime.signal.aborted) {
      void endSession(key, session).catch(() => console.warn("过期会话撤销失败"));
    }
  }
}, 60000).unref();

export async function begin(tenant: TenantId, res: Response) {
  if (!(await sites()).some(site => site.tenant === tenant)) reject(403, "登录渠道尚未开放");
  if (flows.size >= 4096) reject(429, "请稍后再登录");
  const { verifier, challenge } = createPkcePair();
  const token = createOidcRandom();
  const state = createOidcRandom();
  const nonce = createOidcRandom();
  const expiresAt = Date.now() + 600000;
  flows.set(identityTokenHash(token), { state, nonce, verifier, tenant, expiresAt });
  http.replyLogin(res, { kind: "challenge", token, expiresAt });
  return oidc.buildAuthorizeUrl({
    state, nonce, codeChallenge: challenge, tenantHint: tenant,
    scope: "openid profile email offline_access coda.workbench coda.gateway",
    audience: clientId, prompt: "login",
  });
}

function verifyAccess(tokens: OidcTokenResponse, keys: Awaited<ReturnType<typeof oidc.jwks>>["keys"],
  audience: "codaWorkbench" | "codaGateway", account: Account, sid: string) {
  const claims = verifyEs256Jwt({ token: tokens.access_token, keys, issuer, audience, expectedTyp: "at+jwt" });
  const scope = audience === clientId ? "coda.workbench" : "coda.gateway";
  if (claims.azp !== clientId || claims.tenant !== account.tenant || claims.sub !== account.id ||
      claims.sid !== sid || !claims.scope.split(" ").includes(scope)) reject(401, "登录身份校验失败");
  return claims;
}

export async function callback(req: Request, res: Response) {
  const key = identityTokenHash(http.readToken(req, true));
  const flow = flows.get(key);
  if (!flow || flow.expiresAt <= Date.now() || req.query.state !== flow.state || req.query.iss !== issuer) {
    reject(401, "登录请求已失效");
  }
  flows.delete(key);
  const code = z.string().min(1).max(2048).parse(req.query.code);
  if (req.query.error || sessions.size >= 10000) reject(403, "无法完成登录");
  const [tokens, { keys }] = await Promise.all([
    oidc.exchangeCode({ code, codeVerifier: flow.verifier, audience: clientId }), oidc.jwks(),
  ]);
  if (!tokens.id_token || !tokens.refresh_token) reject(401, "授权不完整");
  const id = verifyEs256Jwt({
    token: tokens.id_token, keys, issuer, audience: clientId, expectedTyp: "JWT", expectedNonce: flow.nonce,
  });
  if (id.azp !== clientId || id.tenant !== flow.tenant || !z.uuid().safeParse(id.sub).success) {
    reject(401, "登录账号与所选平台不符");
  }
  const account = { id: id.sub, issuer, tenant: id.tenant, name: id.name || id.preferred_username || id.email || "Coda" };
  verifyAccess(tokens, keys, clientId, account, id.sid);
  let previous: string | undefined;
  try { previous = http.readToken(req); } catch { /* 初次登录没有会话。 */ }
  if (previous) {
    const oldKey = identityTokenHash(previous);
    const old = sessions.get(oldKey);
    if (old) await endSession(oldKey, old).catch(() => console.warn("旧会话撤销失败"));
  }
  const token = createOidcRandom();
  const expiresAt = Date.now() + 7 * 86400000;
  sessions.set(identityTokenHash(token), {
    account, sid: id.sid, refreshToken: tokens.refresh_token, expiresAt, lifetime: new AbortController(),
  });
  http.replyLogin(res, { kind: "authenticated", token, expiresAt });
}

async function rotate(session: Session) {
  const { keys } = await oidc.jwks();
  session.lifetime.signal.throwIfAborted();
  try {
    const tokens = await oidc.refreshToken({ refreshToken: session.refreshToken, audience: "codaGateway" });
    if (!tokens.refresh_token) reject(401, "需要重新登录");
    session.refreshToken = tokens.refresh_token;
    const claims = verifyAccess(tokens, keys, "codaGateway", session.account, session.sid);
    session.lifetime.signal.throwIfAborted();
    session.access = { token: tokens.access_token, expiresAt: claims.exp * 1000 };
    return tokens.access_token;
  } catch (cause) {
    const failure = cause as { refreshUnconsumed?: boolean; oauthError?: string };
    if (failure.oauthError !== "invalid_target" && failure.refreshUnconsumed) throw cause;
    session.lifetime.abort();
    reject(401, "授权已失效，请重新登录");
  }
}

export async function access(session: Session) {
  if (session.expiresAt <= Date.now() || session.lifetime.signal.aborted) reject(401, "请重新登录");
  if (session.access && session.access.expiresAt > Date.now() + 60000) return session.access.token;
  session.rotating ??= rotate(session).finally(() => { session.rotating = undefined; });
  return session.rotating;
}

export async function current(req: Request) {
  let session: Session;
  try { session = lookup(http.readToken(req)); } catch { return null; }
  const token = await access(session).catch(cause => {
    if (session.lifetime.signal.aborted) return null;
    throw cause;
  });
  if (!token) return null;
  const info = await oidc.introspect(token);
  if (!info.active || info.sub !== session.account.id || info.tenant !== session.account.tenant ||
      info.sid !== session.sid || info.aud !== "codaGateway" || info.client_id !== clientId) {
    session.lifetime.abort();
    return null;
  }
  return session.account;
}

export const requireAccount: RequestHandler = (req, res, next) => {
  const session = lookup(http.readToken(req));
  if (req.get("x-coda-tenant") !== session.account.tenant || req.get("x-coda-user") !== session.account.id) {
    res.set("x-coda-identity", "mismatch");
    reject(409, "账号已切换，请重新载入画布");
  }
  res.locals.session = session;
  next();
};

export async function logout(req: Request, res: Response) {
  const session: Session = res.locals.session;
  http.clearSession(res);
  await endSession(identityTokenHash(http.readToken(req)), session);
}
