// 官网 Worker：静态页面交给 Assets，只处理根路径语言分流与两个下载动态路径，安装包信息一律现读 R2 桶 coda-updates，不写死版本号。
//   GET /                        → 按 Cookie / Accept-Language 分流中文首页或 302 到 /en/（爬虫保持 200 中文页）
//   GET /api/latest              → 各平台最新安装包的版本、大小与下载地址
//   GET /download/<平台>          → 302 到 dl.codabot.app 上该平台的最新安装包
// 版本来源与 apps/desktop/shell/scripts/releaseShared.ts 的平台表一致：桌面平台优先读 stable-*-tauri-update.json，尚无新清单时回退旧清单。

// ACT: 只声明用到的 R2 与 Assets 接口，避免为一个文件引入 600 KB 的生成类型；用到更多接口时改用 `wrangler types`。
interface R2Object { key: string; size: number; uploaded: Date }
interface R2ObjectBody extends R2Object { text(): Promise<string> }
interface R2Bucket {
  get(key: string): Promise<R2ObjectBody | null>;
  head(key: string): Promise<R2Object | null>;
}
interface ExecutionContext { waitUntil(promise: Promise<unknown>): void }
interface Env { UPDATES: R2Bucket; ASSETS: { fetch(request: Request): Promise<Response> } }

declare global {
  interface CacheStorage { readonly default: Cache }
}

type Locale = "zh" | "en";
type PlatformId = "macArm64" | "windowsX64" | "linuxX64";
type LinuxPackageFormat = "deb" | "rpm" | "flatpak";
type Installer = { version: string; size: number; uploaded: string; file: string; url: string; formats?: Partial<Record<LinuxPackageFormat, Installer>> };
const linuxPackageFormats: LinuxPackageFormat[] = ["deb", "rpm", "flatpak"];

const prefix = "desktop/";
const publicBase = "https://dl.codabot.app/desktop/";
const langCookieName = "codaLang";
const langCookieMaxAge = 60 * 60 * 24 * 365;
const crawlerPattern = /bot|crawl|spider|slurp|mediapartners|facebookexternalhit|twitterbot|discordbot|slackbot|telegrambot|whatsapp|linkedinbot|applebot|bingpreview/i;
const versionPattern = /^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/;
// ACT: 优先读 Tauri 清单，该平台尚未发布 Tauri 版时回退旧清单；三大桌面平台均发布 Tauri 版后可删除回退项。
const platforms: Record<PlatformId, { manifests: readonly string[]; installer: (version: string) => string }> = {
  macArm64: { manifests: ["stable-macos-arm64-tauri-update.json", "stable-macos-arm64-update.json"], installer: () => "macos-arm64-CodaBot.dmg" },
  windowsX64: { manifests: ["stable-win-x64-tauri-update.json", "stable-win-x64-update.json"], installer: v => `coda-${v}-Setup.exe` },
  linuxX64: { manifests: ["stable-linux-x64-tauri-update.json", "stable-linux-x64-update.json"], installer: v => `coda-${v}-linux-x64.deb` },
};

const errorMessages: Record<Locale, { methodNotAllowed: string; unknownPlatform: string; unsupportedFormat: string; unavailableInstaller: string; serviceUnavailable: string }> = {
  zh: {
    methodNotAllowed: "只支持 GET",
    unknownPlatform: "没有这个平台的安装包",
    unsupportedFormat: "不支持的安装包格式",
    unavailableInstaller: "这个平台暂时没有可下载的安装包",
    serviceUnavailable: "服务暂时不可用，请稍后再试",
  },
  en: {
    methodNotAllowed: "Method not allowed; use GET",
    unknownPlatform: "No installer for this platform",
    unsupportedFormat: "Unsupported package format",
    unavailableInstaller: "No installer is currently available for this platform",
    serviceUnavailable: "Service temporarily unavailable, please try again later",
  },
};

function readLangCookie(header: string | null): Locale | undefined {
  if (!header) return undefined;
  for (const part of header.split(";")) {
    const [rawKey, rawValue] = part.trim().split("=");
    if (rawKey !== langCookieName) continue;
    if (rawValue === "zh" || rawValue === "en") return rawValue;
  }
  return undefined;
}

function matchAcceptLanguage(header: string | null): Locale {
  if (!header) return "zh";
  const parsed = header
    .split(",")
    .map((entry, index) => {
      const [rawTag = "", ...params] = entry.trim().split(";");
      const tag = rawTag.trim().toLowerCase();
      let weight = 1;
      for (const param of params) {
        const [key, value] = param.trim().split("=");
        if (key?.trim().toLowerCase() === "q") weight = Number(value);
      }
      return { tag, weight, index };
    })
    .filter(item => item.tag.length > 0 && Number.isFinite(item.weight) && item.weight > 0 && item.weight <= 1)
    .sort((left, right) => right.weight - left.weight || left.index - right.index);

  let hasSpecificTag = false;
  for (const { tag } of parsed) {
    if (tag === "*") continue;
    hasSpecificTag = true;
    if (tag === "zh" || tag.startsWith("zh-")) return "zh";
    if (tag === "en" || tag.startsWith("en-")) return "en";
  }
  return hasSpecificTag ? "en" : "zh";
}

function preferredLocale(request: Request): Locale {
  const fromCookie = readLangCookie(request.headers.get("Cookie"));
  if (fromCookie) return fromCookie;
  const referer = request.headers.get("Referer");
  if (referer) {
    try {
      const refPath = new URL(referer).pathname;
      if (refPath === "/en" || refPath.startsWith("/en/")) return "en";
    } catch {
      // 忽略异常 Referer，继续看 Accept-Language。
    }
  }
  return matchAcceptLanguage(request.headers.get("Accept-Language"));
}

function langRedirect(location: "/" | "/en/", isHttps: boolean, setCookie?: Locale): Response {
  const headers = new Headers({
    Location: location,
    "Cache-Control": "private, no-store",
    Vary: "Accept-Language, Cookie",
  });
  if (setCookie) {
    const secure = isHttps ? "; Secure" : "";
    headers.set("Set-Cookie", `${langCookieName}=${setCookie}; Path=/; Max-Age=${langCookieMaxAge}; SameSite=Lax${secure}`);
  }
  return new Response(null, { status: 302, headers });
}

async function serveLocalizedRoot(request: Request, env: Env, url: URL): Promise<Response> {
  const isHttps = url.protocol === "https:";
  const langParam = url.searchParams.get("lang");
  if (langParam === "zh" || langParam === "en") {
    return langRedirect(langParam === "en" ? "/en/" : "/", isHttps, langParam);
  }
  if (url.pathname !== "/" || (request.method !== "GET" && request.method !== "HEAD")) {
    return env.ASSETS.fetch(request);
  }
  const userAgent = request.headers.get("User-Agent") ?? "";
  if (!crawlerPattern.test(userAgent)) {
    const saved = readLangCookie(request.headers.get("Cookie"));
    if (saved === "en") return langRedirect("/en/", isHttps);
    if (!saved && matchAcceptLanguage(request.headers.get("Accept-Language")) === "en") {
      return langRedirect("/en/", isHttps);
    }
  }
  const assetResponse = await env.ASSETS.fetch(request);
  const headers = new Headers(assetResponse.headers);
  headers.set("Vary", "Accept-Language, Cookie");
  headers.set("Cache-Control", "private, no-cache");
  return new Response(assetResponse.body, { status: assetResponse.status, statusText: assetResponse.statusText, headers });
}

async function manifestVersion(bucket: R2Bucket, names: readonly string[]): Promise<string | undefined> {
  for (const name of names) {
    const object = await bucket.get(prefix + name);
    if (!object) continue;
    const version = (JSON.parse(await object.text()) as { version?: unknown }).version;
    if (typeof version === "string" && versionPattern.test(version)) return version;
  }
  return undefined;
}

async function installer(bucket: R2Bucket, id: PlatformId, format: LinuxPackageFormat = "deb", product = "bot"): Promise<Installer | undefined> {
  const platform = platforms[id];
  const manifests = product === "bot" ? platform.manifests : [`stable-${product}-linux-x64-tauri-update.json`];
  const version = await manifestVersion(bucket, manifests);
  if (!version) return undefined;
  const slug = product === "bot" ? "coda" : `coda-${product}`;
  if (id === "macArm64") {
    const file = `coda-${version}-macos-arm64.dmg`;
    const object = await bucket.head(prefix + file);
    if (object) return { version, size: object.size, uploaded: object.uploaded.toISOString(), file, url: publicBase + file };
  }
  const file = id === "linuxX64" ? `${slug}-${version}-linux-x64.${format}` : platform.installer(version);
  const object = await bucket.head(prefix + file);
  if (!object) return undefined;
  return { version, size: object.size, uploaded: object.uploaded.toISOString(), file, url: publicBase + file };
}

async function latest(bucket: R2Bucket): Promise<Partial<Record<PlatformId, Installer>>> {
  const ids = Object.keys(platforms) as PlatformId[];
  const found = await Promise.all(ids.map(id => installer(bucket, id)));
  const linux = found[ids.indexOf("linuxX64")];
  if (linux) {
    const formats = await Promise.all(linuxPackageFormats.map(async format => {
      if (format === "deb") return [format, { ...linux }] as const;
      const file = `coda-${linux.version}-linux-x64.${format}`;
      const object = await bucket.head(prefix + file);
      return object ? [format, { version: linux.version, size: object.size, uploaded: object.uploaded.toISOString(), file, url: publicBase + file }] as const : undefined;
    }));
    linux.formats = Object.fromEntries(formats.filter(format => format !== undefined));
  }
  return Object.fromEntries(ids.flatMap((id, i) => (found[i] ? [[id, found[i]]] : [])));
}

const latestCacheSeconds = 60;
const latestCacheKey = new Request("https://site.internal/api/latest");

function json(status: number, body: unknown, maxAge = 0): Response {
  return new Response(typeof body === "string" ? body : JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "X-Content-Type-Options": "nosniff",
      "Cache-Control": maxAge ? `public, max-age=${maxAge}, s-maxage=${maxAge}, stale-while-revalidate=300` : "no-store",
    },
  });
}

async function cachedLatestResponse(env: Env, ctx: ExecutionContext, headOnly: boolean): Promise<Response> {
  const cached = await caches.default.match(latestCacheKey);
  if (cached) {
    return new Response(headOnly ? null : cached.body, { status: cached.status, headers: cached.headers });
  }
  const body = JSON.stringify({ platforms: await latest(env.UPDATES) });
  const response = json(200, body, latestCacheSeconds);
  ctx.waitUntil(caches.default.put(latestCacheKey, response.clone()));
  return headOnly ? new Response(null, { status: response.status, headers: response.headers }) : response;
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const url = new URL(request.url);
    const { pathname, searchParams } = url;
    if (pathname === "/" || pathname === "/en" || pathname === "/en/") {
      return serveLocalizedRoot(request, env, url);
    }
    if (pathname !== "/api/latest" && !pathname.startsWith("/download/")) return env.ASSETS.fetch(request);
    const messages = errorMessages[preferredLocale(request)];
    if (request.method !== "GET" && request.method !== "HEAD") return json(405, { message: messages.methodNotAllowed });
    try {
      if (pathname === "/api/latest") return await cachedLatestResponse(env, ctx, request.method === "HEAD");
      const id = pathname.slice("/download/".length) as PlatformId;
      if (!Object.hasOwn(platforms, id)) return json(404, { message: messages.unknownPlatform });
      const format = searchParams.get("format");
      if (format !== null && (id !== "linuxX64" || !linuxPackageFormats.includes(format as LinuxPackageFormat))) {
        return json(400, { message: messages.unsupportedFormat });
      }
      const product = searchParams.get("product") ?? "bot";
      if (product !== "bot" && (id !== "linuxX64" || !["work", "harness", "science"].includes(product))) {
        return json(400, { message: messages.unknownPlatform });
      }
      const found = await installer(env.UPDATES, id, (format ?? "deb") as LinuxPackageFormat, product);
      if (!found) return json(404, { message: messages.unavailableInstaller });
      return new Response(null, { status: 302, headers: { Location: found.url, "Cache-Control": "no-store" } });
    } catch (error) {
      console.error(JSON.stringify({ message: "site r2 read failed", pathname, error: error instanceof Error ? error.message : String(error) }));
      return json(503, { message: messages.serviceUnavailable });
    }
  },
};
