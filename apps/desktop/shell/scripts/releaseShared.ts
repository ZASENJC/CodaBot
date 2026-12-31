// 自构建（selfBuild.ts）与发布（publishRelease.ts）共用的平台表、版本比较、发布配置与 GitHub 调用。
import { execFileSync } from "node:child_process";
import { createHash, createPrivateKey, createPublicKey } from "node:crypto";
import { readFileSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { join, resolve } from "node:path";
import { harnessAgentProtocol, harnessHostVersion, scienceHostVersion, workbenchHostVersion } from "@coda/contracts/desktop";
import { verifySignedPayload } from "./updateSigning";
import { desktopIdentifier, desktopProductProfiles, previousIdentifier, updatePublicKeys, productUpdatePrefix, resolveDesktopProduct, type DesktopAppProduct } from "./desktopConfig";

export const projectDir = resolve(import.meta.dirname, "../../../..");
const macDeploymentTarget = (() => {
  const config = JSON.parse(readFileSync(join(projectDir, "apps/desktop/shell/tauri.conf.json"), "utf8")) as {
    bundle?: { macOS?: { minimumSystemVersion?: string } };
  };
  return config.bundle?.macOS?.minimumSystemVersion?.trim() || "13.0";
})();
// Bun shell 合併父環境；不能靠「從 env 物件刪除」來阻止私鑰傳給編譯器、smoke 或被啟動的應用。
export function buildEnvironment(): NodeJS.ProcessEnv {
  const env = { ...process.env };
  for (const name of ["CODA_UPDATE_SIGNING_KEY", "CODA_UPDATE_SIGNING_KEY_FILE", "CODA_UPDATE_S3_ACCESS_KEY_ID",
    "CODA_UPDATE_S3_SECRET_ACCESS_KEY", "CODA_UPDATE_GITHUB_TOKEN", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY",
    "CODA_LINUX_GPG_PASSPHRASE", "CODA_LINUX_GPG_HOMEDIR", "CODA_LINUX_GPG_KEY_ID",
    "AWS_SESSION_TOKEN", "DEEPSEEK_API_KEY", "GH_TOKEN", "GITHUB_TOKEN"]) env[name] = "";
  // 与 tauri build（tauri.conf.json 的 minimumSystemVersion）保持同一 MACOSX_DEPLOYMENT_TARGET，
  // 避免 codaUpdate / pack 与 tauri build 之间反复失效 ring / zstd-sys 缓存。
  if (process.platform === "darwin" && !env.MACOSX_DEPLOYMENT_TARGET?.trim()) {
    env.MACOSX_DEPLOYMENT_TARGET = macDeploymentTarget;
  }
  return env;
}
export function desktopTarget() {
  if (process.platform === "darwin" && process.arch === "arm64") return "macArm64";
  if (process.platform === "win32" && process.arch === "x64") return "windowsX64";
  if (process.platform === "linux" && process.arch === "x64") return "linuxX64";
  throw new Error("Tauri 只支持 macOS ARM64、Windows x64 与 Linux x64 发布目标");
}
export const tauriStage = () => resolve(projectDir, "build/desktop/tauri", desktopTarget());
export function releaseArchive(manifest: string, product: DesktopAppProduct = resolveDesktopProduct(), build?: { version: string; hash: string }) {
  if (build) {
    if (!versionPattern.test(build.version) || !/^[a-zA-Z0-9]{1,64}$/.test(build.hash)) throw new Error("更新归档版本或构建标识无效");
    return manifest.replace(/update\.json$/, `${build.version}-${build.hash}.tar.zst`);
  }
  const top = desktopProductProfiles[product].topDirOther;
  return manifest.replace(/update\.json$/, manifest.includes("-macos-") ? `${top}.app.tar.zst` : `${top}.tar.zst`);
}

export function matchesArchive(manifest: string, product: DesktopAppProduct, build: { version: string; hash: string; artifact?: { file?: string } }) {
  return build.artifact?.file === releaseArchive(manifest, product, build)
    || build.artifact?.file === releaseArchive(manifest, product);
}

export function parseManifestName(name: string, product: DesktopAppProduct): { channel: string; platform: string; arch: string } | undefined {
  const match = product === "bot"
    ? /^([a-z0-9]+)-(win|macos|linux)-(x64|arm64)-tauri-update\.json$/.exec(name)
    : new RegExp(`^([a-z0-9]+)-${product}-(win|macos|linux)-(x64|arm64)-tauri-update\\.json$`).exec(name);
  if (!match) return undefined;
  return { channel: match[1]!, platform: match[2]!, arch: match[3]! };
}

export function productReleaseDir(target: TargetName, version: string, product: DesktopAppProduct = resolveDesktopProduct()) {
  return product === "bot"
    ? join(projectDir, "build/desktop/releases", target, version)
    : join(projectDir, "build/desktop/releases", product, target, version);
}
// 发布暂存目录：模块包、远端助手与 SHA256SUMS 都放这里；selfBuild.ts 提前构建与 publishRelease.ts 共用。
export function publishStagingDir(version: string, product: DesktopAppProduct = resolveDesktopProduct()) {
  return join(projectDir, "build/desktop/publish", product === "bot" ? version : `${product}-${version}`);
}
// selfBuild.ts 提前构建成功后在各模块子目录记下所用提交，publishRelease.ts 只复用同一提交打出的包。
export const prebuiltCommitFile = "prebuiltCommit.txt";

// 更新包布局版本，写在随包 version.json、清单与布局 2 签名载荷的 layoutVersion（缺省按 1）。1 是带 Bun 的 sidecar 布局，2 是 N5-B 起的单 Rust 宿主布局。
export const bunLayout = 1 as const;
export const nativeLayout = 2 as const;
export type LayoutVersion = typeof bunLayout | typeof nativeLayout;
export function parseLayoutVersion(layoutVersion: unknown): LayoutVersion {
  if (layoutVersion === undefined || layoutVersion === bunLayout) return bunLayout;
  if (layoutVersion === nativeLayout) return nativeLayout;
  throw new Error(`未知的更新包布局版本：${String(layoutVersion)}`);
}
// ACT: 与 crates/codaCore/src/updateLayout.rs 的必需文件表一一对应，改一处须同步另一处；这里只验存在，类型、非空与执行位由客户端核对。
export function layoutFiles(layoutVersion: unknown, platform: "macos" | "win" | "linux") {
  const layout = parseLayoutVersion(layoutVersion);
  const resources = platform === "macos" ? "Contents/Resources" : "Resources";
  const helper = platform === "win" ? "codaUpdate.exe" : "codaUpdate";
  if (layout === bunLayout) return [`${resources}/app/sidecar.js`, `${resources}/app/${helper}`];
  const host = platform === "macos" ? "Contents/MacOS/coda-desktop" : platform === "win" ? "bin/launcher.exe" : "bin/launcher";
  return [host, `${resources}/app/${helper}`, `${resources}/app/web/index.html`, ...(platform === "macos" ? ["Contents/Info.plist"] : [])];
}
export const versionPattern =/^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/;

export const targetNames = ["windowsX64", "macArm64", "linuxX64"] as const;
export type TargetName = typeof targetNames[number];
export type TargetMeta = { label: string; installers: (version: string) => string[]; isInstaller: (name: string) => boolean; manifest: string };


export const linuxPackageFormats = ["deb", "rpm", "flatpak"] as const;
export type LinuxPackageFormat = (typeof linuxPackageFormats)[number];

export function requestedLinuxFormats(raw = process.env.CODA_LINUX_PACKAGE_FORMATS): LinuxPackageFormat[] {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed) return [...linuxPackageFormats];
  const requested = trimmed.split(",").map(item => item.trim()).filter(Boolean);
  const selected: LinuxPackageFormat[] = [];
  for (const item of requested) {
    if (!(linuxPackageFormats as readonly string[]).includes(item)) {
      throw new Error(`不支持的 CODA_LINUX_PACKAGE_FORMATS：${item}（仅允许 deb、rpm、flatpak）`);
    }
    const format = item as LinuxPackageFormat;
    if (!selected.includes(format)) selected.push(format);
  }
  if (!selected.length) throw new Error("CODA_LINUX_PACKAGE_FORMATS 不能为空。");
  return selected;
}

export const linuxInstallers = (version: string, architecture = "x64", product: DesktopAppProduct = "bot") =>
  linuxPackageFormats.map(format => `${desktopProductProfiles[product].slug}-${version}-linux-${architecture}.${format}`);

export function targetsForProduct(product: DesktopAppProduct = resolveDesktopProduct()): Record<TargetName, TargetMeta> {
  const profile = desktopProductProfiles[product];
  return {
    windowsX64: {
      label: "Windows x64",
      installers: version => [`${profile.slug}-${version}-Setup.exe`],
      isInstaller: name => name.endsWith("-Setup.exe"),
      manifest: `${productUpdatePrefix(product, "stable", "win", "x64")}update.json`,
    },
    macArm64: {
      label: "macOS ARM64",
      installers: () => [profile.dmgName],
      isInstaller: name => name.endsWith(".dmg"),
      manifest: `${productUpdatePrefix(product, "stable", "macos", "arm64")}update.json`,
    },
    linuxX64: {
      label: "Linux x64",
      installers: version => linuxInstallers(version, "x64", product),
      isInstaller: name => linuxPackageFormats.some(format => name.endsWith(`.${format}`)),
      manifest: `${productUpdatePrefix(product, "stable", "linux", "x64")}update.json`,
    },
  };
}

export const targets = targetsForProduct("bot");

export function parseVersion(raw: string | undefined) {
  const version = raw?.replace(/^v/, "");
  if (!version || !versionPattern.test(version)) throw new Error("版本号必须为 X.Y.Z 或 X.Y.Z-(dev|alpha|beta|rc).N");
  return version;
}

export function parseTargets(raw: string | undefined): TargetName[] {
  const names = (raw || "all").split(",").map(name => name.trim()).filter(Boolean);
  if (names.includes("all")) return [...targetNames];
  const unknown = names.filter(name => !targetNames.includes(name as TargetName));
  if (!names.length || unknown.length) throw new Error(`不支持的平台：${unknown.join(",") || "（空）"}`);
  return targetNames.filter(name => names.includes(name));
}

// semver 中数字预发布标识低于字母标识，dev 映射为 0 后顺序为 dev < alpha < beta < rc < 正式版。
export function compareVersions(a: string, b: string) {
  return Bun.semver.order(a.replace("-dev.", "-0."), b.replace("-dev.", "-0."));
}

// 0.x.y 仍属内测开发版（dev），主版本号 >= 1 且无预发布后缀时才是正式版。
export const isStable = (version: string) => !version.includes("-") && !version.startsWith("0.");

// 旧版本不能覆盖更新源：任一平台的线上清单已是更高版本时停止发布（同版本允许重传），并返回各平台线上原布局版本。
export async function assertRemoteNotNewer(version: string, manifests: string[], builds?: Map<string, string>, digests?: Map<string, string>, conditions?: Map<string, string>, product: DesktopAppProduct = resolveDesktopProduct()): Promise<Map<string, LayoutVersion | undefined>> {
  const remoteLayouts = new Map<string, LayoutVersion | undefined>();
  const baseUrl = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").replace(/\/+$/, "");
  if (!baseUrl) throw new Error("发布需要可读取的主更新源");
  for (const name of manifests) {
    let response: Response;
    try {
      response = await fetch(`${baseUrl}/${name}?t=${Date.now()}`, { headers: { "Accept-Encoding": "identity" }, signal: AbortSignal.timeout(30_000) });
    } catch (error) {
      throw new Error(`读取线上更新清单失败：${name}；无法确认不会回退版本，已停止发布。`, { cause: error });
    }
    if (response.status === 404) {
      conditions?.set(name, "If-None-Match: *");
      continue;
    }
    if (!response.ok) throw new Error(`读取线上更新清单失败（HTTP ${response.status}）：${name}；已停止发布。`);
    const remote = await response.json().catch(() => undefined) as { version?: unknown; hash?: unknown; layoutVersion?: unknown; signedRelease?: string; identifier?: string } | undefined;
    if (typeof remote?.version !== "string" || !versionPattern.test(remote.version)) throw new Error(`线上更新清单版本无效：${name}`);
    if (builds && remote.version === version && remote.hash !== builds.get(name)) {
      throw new Error(`${name} 已发布同版本的另一构建，请使用新版本号。`);
    }
    if (digests && remote.version === version) {
      const signature = remote.signedRelease ?? await (await onlineFile(name.replace(/\.json$/, ".sig.json"))).text();
      const signed = signedContent(signature, name);
      if (signed.hash !== remote.hash || signed.tarSha256 !== digests.get(name)) {
        throw new Error(`${name} 已公开的同版归档内容不同，不能覆盖`);
      }
    }
    const etag = response.headers.get("etag");
    if (conditions && !etag) throw new Error(`${name} 缺少 ETag，无法确认切换期间版本未变`);
    if (etag) conditions?.set(name, `If-Match: ${etag}`);
    const target = parseManifestName(name, product);
    if (!target || (remote.identifier !== desktopIdentifier(product, target.platform) && remote.identifier !== previousIdentifier(product))) {
      throw new Error(`${name} 的应用标识与目标平台或产品不一致`);
    }
    const layout = parseLayoutVersion(remote.layoutVersion);
    remoteLayouts.set(name, remote.identifier === previousIdentifier(product) ? undefined : layout);
    if (compareVersions(remote.version, version) > 0) {
      throw new Error(`线上 ${name} 已是 ${remote.version}，高于本次 ${version}；旧版本不能覆盖更新源。`);
    }
  }
  return remoteLayouts;
}

// 线上更新源是否已有该文件；只认 200 与 404，其他状态停止发布。
export async function remoteFileExists(name: string) {
  const baseUrl = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").replace(/\/+$/, "");
  let response: Response;
  try {
    response = await fetch(`${baseUrl}/${name}?t=${Date.now()}`, { method: "HEAD", signal: AbortSignal.timeout(30_000) });
  } catch (error) {
    throw new Error(`读取线上文件失败：${name}；已停止发布。`, { cause: error });
  }
  if (response.status === 404) return false;
  if (!response.ok) throw new Error(`读取线上文件失败（HTTP ${response.status}）：${name}；已停止发布。`);
  return true;
}

export async function sha256File(path: string) {
  const hash = createHash("sha256");
  for await (const chunk of file(path).stream()) hash.update(chunk);
  return hash.digest("hex");
}

// 随构建快照记录签名配置与对应包内容的绑定。记录只留在构建目录，不进入发布清单。
export const linuxSigningRecord = "linuxSigning.json";
export async function linuxPackageStamp(path: string, keyId: string) {
  const digest = await sha256File(path);
  return createHash("sha256").update(keyId.trim()).update("\0").update(digest).digest("hex");
}

export function git(...args: string[]) {
  return execFileSync("git", args, { cwd: projectDir, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
}

// GitHub 偶发断连（EOF、超时、5xx）时有限重试；新建 Release 不是幂等操作，不重试，失败后整体重跑发布即可。
const transientGh = /\bEOF\b|ECONNRESET|ETIMEDOUT|timed? ?out|TLS handshake|connection (?:reset|refused)|HTTP 5\d\d/i;
export function gh(args: string[], options: { repo?: string; input?: string } = {}) {
  const full = options.repo ? [...args, "--repo", options.repo] : args;
  const attempts = args[0] === "release" && args[1] === "create" ? 1 : 3;
  for (let attempt = 1; ; attempt++) {
    try {
      return execFileSync("gh", full, { cwd: projectDir, encoding: "utf8", input: options.input, stdio: ["pipe", "pipe", "pipe"] }).trim();
    } catch (error) {
      const stderr = String((error as { stderr?: unknown }).stderr ?? "");
      if (attempt >= attempts || !transientGh.test(stderr)) throw error;
      console.warn(`gh ${args.slice(0, 2).join(" ")} 网络异常，${attempt * 3} 秒后重试：${stderr.trim().split("\n")[0]}`);
      Bun.sleepSync(attempt * 3000);
    }
  }
}

// 发布配置一次查完：自构建开工前调用一次，publishRelease 发布前再调用，避免构建几十分钟后才发现缺配置或提交未推送。
export function publishConfig(commit: string) {
  const signingKey = process.env.CODA_UPDATE_SIGNING_KEY?.trim()
    || (process.env.CODA_UPDATE_SIGNING_KEY_FILE ? readFileSync(resolve(process.env.CODA_UPDATE_SIGNING_KEY_FILE), "utf8").trim() : "");
  const publicKeys = (process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? "").split(",").map(key => key.trim()).filter(Boolean);
  const accessKeyId = process.env.CODA_UPDATE_S3_ACCESS_KEY_ID ?? process.env.AWS_ACCESS_KEY_ID;
  const secretAccessKey = process.env.CODA_UPDATE_S3_SECRET_ACCESS_KEY ?? process.env.AWS_SECRET_ACCESS_KEY;
  const s3Endpoint = (process.env.CODA_UPDATE_S3_ENDPOINT ?? "").trim().replace(/\/+$/, "");
  const s3Target = /^s3:\/\/([^/]+)\/?(.*)$/.exec((process.env.CODA_UPDATE_S3_TARGET || "s3://coda-updates/desktop").replace(/\/+$/, ""));
  const mirrorRepo = process.env.CODA_UPDATE_GITHUB_REPOSITORY?.trim();
  const missing = [
    !signingKey && "CODA_UPDATE_SIGNING_KEY",
    !publicKeys.length && "CODA_DESKTOP_UPDATE_PUBLIC_KEYS",
    !accessKeyId && "CODA_UPDATE_S3_ACCESS_KEY_ID",
    !secretAccessKey && "CODA_UPDATE_S3_SECRET_ACCESS_KEY",
    !s3Endpoint && "CODA_UPDATE_S3_ENDPOINT（https://<账号 ID>.r2.cloudflarestorage.com）",
    !s3Target && "CODA_UPDATE_S3_TARGET（s3://<桶>/<目录>）",
    mirrorRepo && !process.env.CODA_UPDATE_GITHUB_TOKEN && "CODA_UPDATE_GITHUB_TOKEN",
  ].filter(Boolean);
  if (missing.length) throw new Error(`缺少发布配置：${missing.join("、")}（见 docs/development.md「发布配置」）`);
  const signingPublicKey = createPublicKey(createPrivateKey(signingKey)).export({ format: "jwk" }).x!;
  if (!publicKeys.includes(signingPublicKey)) throw new Error("签名私钥对应的公钥不在 CODA_DESKTOP_UPDATE_PUBLIC_KEYS 中，客户端将拒绝此签名。");
  for (const tool of ["gh", "rclone"]) if (!Bun.which(tool)) throw new Error(`缺少命令：${tool}`);
  const repo = currentRepo();
  try {
    gh(["api", `repos/${repo}/commits/${commit}`, "-q", ".sha"]);
  } catch (error) {
    throw new Error(`无法在 ${repo} 上找到提交 ${commit.slice(0, 8)}；先推送分支与标签再发布。`, { cause: error });
  }
  return {
    repo, signingKey, accessKeyId: accessKeyId!, secretAccessKey: secretAccessKey!, s3Endpoint,
    bucket: s3Target![1]!, prefix: s3Target![2] ? `${s3Target![2]}/` : "", mirrorRepo,
  };
}

export type ReleaseInfo = { tag: string; draft: boolean; prerelease: boolean; createdAt: string; body: string; assets: string[] };

export function listReleases(repo: string): ReleaseInfo[] {
  const raw = gh(["api", `repos/${repo}/releases?per_page=100`, "--jq",
    "[.[] | {tag: .tag_name, draft, prerelease, createdAt: .created_at, body: (.body // \"\"), assets: [.assets[].name]}]"]);
  return JSON.parse(raw);
}

export const currentRepo = () => gh(["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"]);

const isComplete = (release: ReleaseInfo, mirror = false) => targetNames.every(name =>
  targets[name].installers(release.tag.slice(1)).every(file => release.assets.includes(file))
  && (!mirror || [targets[name].manifest, targets[name].manifest.replace(/\.json$/, ".sig.json")].every(file => release.assets.includes(file))))
  && (mirror || release.assets.includes("SHA256SUMS"));

// 主仓库只有正式版能设为 latest；GitHub 备源靠 releases/latest/download 分发更新，预发布版也要设。
// 两者都要求全平台齐全，且仓库里没有更高的已发布版本（重跑的旧版本晚发布时不能抢走 latest）。
export function shouldBeLatest(repo: string, version: string, complete: boolean, options: { stableOnly: boolean }) {
  if (!complete || (options.stableOnly && !isStable(version))) return false;
  const newer = listReleases(repo).find(r => !r.draft && (!options.stableOnly || !r.prerelease)
    && versionPattern.test(r.tag.slice(1)) && isComplete(r, !options.stableOnly) && compareVersions(r.tag.slice(1), version) > 0);
  if (newer) console.log(`${repo} 已有更高的 ${newer.tag}，v${version} 不设为 latest`);
  return !newer;
}

// 两次发布同时进行时可能各自判断成最新：发布后再核对一次，latest 必须落在最高的全平台正式版上。
export function keepLatestOnNewest(repo: string, mirror = false) {
  const top = listReleases(repo)
    .filter(r => !r.draft && !r.prerelease && versionPattern.test(r.tag.slice(1)) && isComplete(r, mirror))
    .sort((a, b) => compareVersions(b.tag.slice(1), a.tag.slice(1)))[0];
  if (!top) return;
  let now = "";
  try {
    now = gh(["api", `repos/${repo}/releases/latest`, "-q", ".tag_name"]);
  } catch {
    // 仓库还没有 latest。
  }
  if (now === top.tag) return;
  gh(["release", "edit", top.tag, "--latest"], { repo });
  console.log(`${repo} 的 latest 由 ${now || "（无）"} 改为 ${top.tag}`);
}

// 发布进程和维护者命令都从客户端可读的入口核对结果。版本与文件名由本次发布决定。
async function onlineFile(name: string, method: "GET" | "HEAD" = "GET") {
  const base = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").replace(/\/+$/, "");
  if (!base || !/^[a-zA-Z0-9._-]+$/.test(name)) throw new Error("更新文件地址无效");
  const response = await fetch(`${base}/${name}?t=${Date.now()}`, { method, headers: { "Accept-Encoding": "identity" }, signal: AbortSignal.timeout(30_000), redirect: "error" });
  if (response.status !== 200) throw new Error(`${name} 返回 HTTP ${response.status}`);
  return response;
}

async function verifyOnlineSize(name: string, size?: number) {
  const response = await onlineFile(name, "HEAD");
  const length = Number(response.headers.get("content-length"));
  if (!Number.isSafeInteger(length) || length <= 0 || (size !== undefined && size !== length)) {
    throw new Error(`${name} 文件大小与发布记录不一致`);
  }
}

function signedContent(text: string, name: string) {
  for (const raw of updatePublicKeys.split(",")) {
    if (!raw.trim()) continue;
    const key = createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x: raw.trim() }, format: "jwk" });
    const content = verifySignedPayload(text, key);
    if (content) return content;
  }
  throw new Error(`${name} 签名校验失败`);
}

export const moduleHosts = { workbench: workbenchHostVersion, harness: harnessHostVersion, science: scienceHostVersion };
export async function verifyOnlineModules(version: string) {
  await Promise.all((["workbench", "harness", "science", "harnessAgent"] as const).map(async kind => {
    const name = `${kind}-${version}`;
    const payload = signedContent(await (await onlineFile(`${name}.sig.json`)).text(), name);
    if (payload.kind !== kind || payload.version !== version) throw new Error(`${name} 模块版本或类型不一致`);
    if (kind === "harnessAgent" ? payload.protocol !== harnessAgentProtocol : payload.hostVersion !== moduleHosts[kind]) {
      throw new Error(`${name} 与当前宿主接口或远端协议不一致`);
    }
    const files = payload.files as Record<string, { size: number }>;
    const parts = kind === "harnessAgent" ? ["linuxX64", "linuxArm64"] : ["js", "css"];
    await Promise.all(parts.map(async part => {
      const agent = kind === "harnessAgent";
      const size = files?.[agent ? part : `${kind}.${part}`]?.size;
      if (!Number.isSafeInteger(size) || size <= 0) throw new Error(`${name} 缺少 ${part} 大小`);
      await verifyOnlineSize(`${name}${agent ? "-" : "."}${part}`, size);
    }));
  }));
}

type PublishedAsset = { name: string; digest?: string; size: number; state: string };
export function releaseAssets(repo: string, tag: string) {
  const published = JSON.parse(gh(["api", `repos/${repo}/releases/tags/${tag}`])) as {
    draft: boolean; tag_name: string; assets: PublishedAsset[]; html_url: string;
  };
  if (published.draft || published.tag_name !== tag) throw new Error(`${tag} 尚未公开`);
  return published;
}

export async function verifyPublished(repo: string, tag: string, product: DesktopAppProduct, version: string,
  selected: readonly TargetName[], builds?: Map<string, string>) {
  const published = releaseAssets(repo, tag);
  const sums = gh(["release", "download", tag, "--pattern", "SHA256SUMS", "--output", "-"], { repo }).split(/\r?\n/);
  const meta = targetsForProduct(product);
  await Promise.all(selected.map(async target => {
    const { manifest, installers } = meta[target];
    const [raw, signature] = await Promise.all([
      onlineFile(manifest).then(r => r.json()),
      onlineFile(manifest.replace(/\.json$/, ".sig.json")).then(r => r.text()),
    ]);
    const info = raw as Record<string, unknown> & { version: string; hash: string; artifact: { file: string }; transfer?: string };
    const signed = signedContent(signature, manifest);
    const parsed = parseManifestName(manifest, product)!;
    if (info.schemaVersion !== 1 || info.version !== version || info.identifier !== desktopIdentifier(product, parsed.platform)
        || info.channel !== parsed.channel || info.platform !== parsed.platform || info.arch !== parsed.arch
        || !matchesArchive(manifest, product, info) || (builds && builds.get(manifest) !== info.hash)
        || (info.signedRelease !== undefined && info.signedRelease !== signature)
        || ["identifier", "channel", "platform", "arch", "version", "hash", "layoutVersion"].some(k => info[k] !== signed[k])) {
      throw new Error(`${manifest} 与本次发布或签名不一致`);
    }
    const transfer = info.transfer ? signedContent(info.transfer, manifest) : undefined;
    if (transfer && (transfer.kind !== "desktopTransfer" || transfer.hash !== info.hash || transfer.tarSha256 !== signed.tarSha256)) {
      throw new Error(`${manifest} 差分信息与签名不一致`);
    }
    await verifyOnlineSize(info.artifact.file, transfer?.fullSize as number | undefined);
    if (info.patchFrom !== undefined) {
      if (typeof info.patchFrom !== "string" || !/^[a-zA-Z0-9]{1,64}$/.test(info.patchFrom)) throw new Error("补丁基线无效");
      await verifyOnlineSize(manifest.replace(/update\.json$/, `${info.patchFrom}.patch`));
    }
    for (const name of installers(version)) {
      const asset = published.assets.find(a => a.name === name);
      if (asset?.state !== "uploaded" || !asset.digest?.startsWith("sha256:")
          || !sums.includes(`${asset.digest.slice(7)}  ${name}`)) throw new Error(`${name} 缺失或与 SHA256SUMS 不一致`);
      await verifyOnlineSize(name, asset.size);
      if (target === "macArm64") await verifyOnlineSize(`${desktopProductProfiles[product].slug}-${version}-macos-arm64.dmg`, asset.size);
    }
  }));
  if (product === "bot") await verifyOnlineModules(version);
  console.log(`已核对 ${tag}，${selected.join(", ")}：${published.html_url}`);
}
