// 发布：校验产物 → 版本闸门 → 签名清单与工作台包 → 草稿 Release（安装包 + SHA256SUMS）→ 上传 R2 → 公开 Release
// → 核对 latest → GitHub 备源 → 说明缺中英文时写提醒 issue。自构建链路（selfBuild.ts）构建完成后只经这里发布。
// 用法：bun apps/desktop/shell/scripts/publishRelease.ts <版本号> [平台,...] [--product <bot|work|harness|science>] [--commit <提交>]
//   [--dryRun <新目录> [--previewKey <测试私钥>]]；产物读 build/desktop/releases/<平台>/<版本号>/。
// 环境：CODA_UPDATE_SIGNING_KEY 或 CODA_UPDATE_SIGNING_KEY_FILE、CODA_DESKTOP_UPDATE_PUBLIC_KEYS、
//   CODA_UPDATE_S3_ACCESS_KEY_ID、CODA_UPDATE_S3_SECRET_ACCESS_KEY、可选 CODA_UPDATE_S3_ENDPOINT / CODA_UPDATE_S3_TARGET；
//   可选 CODA_UPDATE_GITHUB_REPOSITORY + CODA_UPDATE_GITHUB_TOKEN（GitHub 备源）；可选 DEEPSEEK_API_KEY（发布说明）；
//   gh 已登录或 GH_TOKEN；rclone。
import { $ } from "bun";
import { execFile, execFileSync } from "node:child_process";
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync } from "node:crypto";
import { constants, lstatSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeAtomicSync } from "@coda/file";
import { basename, dirname, join, resolve } from "node:path";
import { parseArgs, promisify } from "node:util";
import officialKeys from "../updateKeys.json";
import { desktopProductProfiles, productEnv, resolveDesktopProduct } from "./desktopConfig";
import { manualReinstallMarker, pendingMarker, reportMissingNotes, writeNotes, type ReleaseNotes } from "./releaseNotes";
import { signPayload, verifySignedPayload } from "./updateSigning";
import {
  parseWorkbenchReleasePayload, parseHarnessReleasePayload, parseScienceReleasePayload, parseHarnessAgentReleasePayload,
} from "@coda/contracts/desktop";
import {
  assertRemoteNotNewer, buildEnvironment, gh, git, isStable, keepLatestOnNewest, nativeLayout, parseLayoutVersion, parseTargets, parseVersion, prebuiltCommitFile, productReleaseDir, projectDir, publishConfig, publishStagingDir, matchesArchive,
  linuxPackageStamp, linuxSigningRecord, moduleHosts, verifyOnlineModules, verifyPublished, remoteFileExists, sha256File, shouldBeLatest, targetNames, targetsForProduct, type LayoutVersion, type TargetName,
} from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    product: { type: "string" },
    commit: { type: "string" },
    dryRun: { type: "string" },
    previewKey: { type: "string" },
  },
});
if (positionals.length < 1 || positionals.length > 2) throw new Error("用法：publishRelease.ts <版本> [平台,...] [--product <bot|work|harness|science>] [--commit <提交>] [--dryRun <新目录> [--previewKey <测试私钥>]]");
const product = resolveDesktopProduct(values.product ?? process.env.CODA_APP_PRODUCT);
const profile = desktopProductProfiles[product];
const isStandalone = product !== "bot";
const productTargets = targetsForProduct(product);
const version = parseVersion(positionals[0]);
const selected = parseTargets(positionals[1]);
const tag = isStandalone ? `${product}-v${version}` : `v${version}`;
const releaseTitle = `${profile.name} v${version}`;
const commit = values.commit ?? git("rev-parse", "HEAD");
const complete = targetNames.every(name => selected.includes(name));

// 預演一律停在新的本機目錄；不讀正式發布設定、不呼叫 gh/rclone，也不把測試簽名寫回原快照。
const preview = values.dryRun === undefined ? undefined : resolve(values.dryRun);
if (values.previewKey !== undefined && !preview) throw new Error("--previewKey 只能用於 --dryRun");
const dirOf = (target: TargetName) => productReleaseDir(target, version, product);
const config = preview ? undefined : publishConfig(commit);
const repo = config?.repo;
const signingEnv = (() => {
  if (config) return { CODA_UPDATE_SIGNING_KEY: config.signingKey, CODA_DESKTOP_UPDATE_PUBLIC_KEYS: process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS };
  const key = values.previewKey ? createPrivateKey(readFileSync(resolve(values.previewKey))) : generateKeyPairSync("ed25519").privateKey;
  const publicKey = createPublicKey(key).export({ format: "jwk" }).x!;
  const productionKeys = `${officialKeys},${process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? ""}`.split(",").map(value => value.trim());
  if (key.asymmetricKeyType !== "ed25519" || productionKeys.includes(publicKey)) throw new Error("預演只允許隔離用 Ed25519 密鑰");
  mkdirSync(preview!, { mode: 0o700 }); // EEXIST：不碰已有資料。
  writeAtomicSync(join(preview!, "publicKey.txt"), `${publicKey}\n`, { exclusive: true });
  return { CODA_UPDATE_SIGNING_KEY: key.export({ type: "pkcs8", format: "pem" }).toString(), CODA_DESKTOP_UPDATE_PUBLIC_KEYS: publicKey };
})();

// 标签已存在时必须指向本次构建的提交。
let tagCommit = "";
if (repo) try {
  tagCommit = gh(["api", `repos/${repo}/commits/${tag}`, "-q", ".sha"]);
} catch (error) {
  if (!/HTTP (404|422)\b/.test(String((error as { stderr?: unknown }).stderr ?? ""))) throw error;
}
if (tagCommit && tagCommit !== commit) throw new Error(`${tag} 指向 ${tagCommit.slice(0, 8)}，不是本次构建的 ${commit.slice(0, 8)}；请使用新版本号。`);

const platforms = selected.map(target => {
  let dir = dirOf(target);
  if (!existsSync(dir)) throw new Error(`${target} 的产物目录不存在：${dir}`);
  const allFiles = readdirSync(dir, { withFileTypes: true }).filter(entry => entry.isFile()).map(entry => entry.name);
  const installers = productTargets[target].installers(version);
  for (const installer of installers) {
    if (!allFiles.includes(installer)) throw new Error(`${productTargets[target].label} 缺少安装包 ${installer}：${dir}`);
  }
  const manifest = productTargets[target].manifest;
  if (!allFiles.includes(manifest)) throw new Error(`${productTargets[target].label} 缺少更新清单 ${manifest}：${dir}`);
  const built = JSON.parse(readFileSync(join(dir, manifest), "utf8"));
  if (built.version !== version) throw new Error(`${manifest} 的版本是 ${built.version}，不是 ${version}`);
  const layoutVersion = parseLayoutVersion(built.layoutVersion);
  const prefix = manifest.slice(0, -"update.json".length);
  if (!matchesArchive(manifest, product, built) || !allFiles.includes(built.artifact.file)) throw new Error(`${manifest} 的完整包無效`);
  const files = [...installers, manifest, built.artifact.file, ...allFiles.filter(name =>
    name.startsWith(prefix) && /^[a-zA-Z0-9]{1,64}\.patch$/.test(name.slice(prefix.length)))];
  if (preview) {
    const copy = join(preview, target);
    mkdirSync(copy);
    for (const name of files) copyFileSync(join(dir, name), join(copy, name), constants.COPYFILE_EXCL);
    if (target === "linuxX64" && existsSync(join(dir, linuxSigningRecord))) {
      copyFileSync(join(dir, linuxSigningRecord), join(copy, linuxSigningRecord), constants.COPYFILE_EXCL);
    }
    dir = copy;
  }
  return { target, dir, files, installers, manifest, layoutVersion, hash: built.hash as string };
});
// 复用快照时，要求启用包签名的构建已完成，且签名步骤之后安装包未被替换。
for (const platform of platforms) {
  const keyId = process.env.CODA_LINUX_GPG_KEY_ID?.trim();
  if (platform.target !== "linuxX64" || !keyId) continue;
  const recordPath = join(platform.dir, linuxSigningRecord);
  const signedPackages = existsSync(recordPath) ? JSON.parse(readFileSync(recordPath, "utf8")) : null;
  for (const name of platform.installers) {
    if (!name.endsWith(".rpm") && !name.endsWith(".flatpak")) continue;
    if (signedPackages?.[name] !== await linuxPackageStamp(join(platform.dir, name), keyId)) {
      throw new Error(`${name} 缺少匹配的包签名记录，请用当前签名配置重新生成 Linux 快照。`);
    }
  }
}
const manifests = platforms.map(p => p.manifest);
const builds = new Map(platforms.map(p => [p.manifest, p.hash]));
const remoteLayouts = preview ? new Map<string, LayoutVersion | undefined>() : await assertRemoteNotNewer(version, manifests, builds, undefined, undefined, product);
console.log(`发布 ${tag}（${profile.name}）：${selected.join(", ")}${complete ? "" : "（部分平台）"}`);

for (const p of platforms) {
  await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/signUpdate.ts")} ${p.dir}`
    .env({ ...buildEnvironment(), ...productEnv(profile), ...signingEnv });
  p.files.push(p.manifest.replace(/\.json$/, ".sig.json"));
}

// 仅 Coda Bot 发布独立按需下载的 Workbench / Harness / Science 模块包；独立桌面 App 已内嵌对应前端且不含他模块。
const stagingRoot = preview ? join(preview, "release") : publishStagingDir(version, product);
mkdirSync(stagingRoot, { recursive: true });
// 预构建输入可以复用。校验和、说明和签名输出只属于一次发布。
const staging = preview ? stagingRoot : mkdtempSync(join(stagingRoot, "publish"));
if (!preview) process.on("exit", () => rmSync(staging, { recursive: true, force: true }));
// 候选构建不接触发布密钥。只复用同一提交的私有暂存件，按当前契约复核并从实际字节重建签名载荷。
const signingPrivateKey = createPrivateKey(signingEnv.CODA_UPDATE_SIGNING_KEY);
const digests = new Map<string, string>();
for (const p of platforms) {
  const signature = readFileSync(join(p.dir, p.manifest.replace(/\.json$/, ".sig.json")), "utf8");
  const payload = verifySignedPayload(signature, signingPrivateKey);
  if (typeof payload?.tarSha256 !== "string" || payload.hash !== p.hash) throw new Error("更新归档签名与构建标识不一致");
  digests.set(p.manifest, payload.tarSha256);
}
const parsers = {
  workbench: parseWorkbenchReleasePayload, harness: parseHarnessReleasePayload,
  science: parseScienceReleasePayload, harnessAgent: parseHarnessAgentReleasePayload,
};
function signPrepared(kind: keyof typeof parsers, sigPath: string, files: Record<string, string>) {
  if (preview) return false;
  const dir = join(stagingRoot, "unsigned", kind);
  const marker = join(dir, prebuiltCommitFile);
  if (!existsSync(marker)) return false;
  try {
    if (readFileSync(marker, "utf8").trim() !== commit) return false;
    const payload = parsers[kind](readFileSync(join(dir, "unsigned.json"), "utf8"));
    if (payload.version !== version || payload.kind !== kind) return false;
    if (payload.kind !== "harnessAgent" && payload.hostVersion !== moduleHosts[payload.kind]) return false;
    const checked: Record<string, { size: number; sha256: string }> = {};
    mkdirSync(dirname(sigPath), { recursive: true });
    for (const [key, path] of Object.entries(files)) {
      const entry = (payload.files as typeof checked)[key];
      const source = join(dir, basename(path));
      const meta = lstatSync(source);
      if (!entry || !meta.isFile() || entry.size !== meta.size) return false;
      const content = readFileSync(source);
      const sha256 = createHash("sha256").update(content).digest("hex");
      if (content.length !== entry.size || sha256 !== entry.sha256) return false;
      checked[key] = { sha256, size: content.length };
      writeAtomicSync(path, content, { mode: 0o644 });
    }
    const api = payload.kind === "harnessAgent" ? { protocol: payload.protocol } : { hostVersion: payload.hostVersion };
    writeAtomicSync(sigPath, JSON.stringify(signPayload({ kind, version, ...api, files: checked }, signingPrivateKey)), { mode: 0o644 });
    return true;
  } catch {
    console.warn(`${kind} 预构建包不可用，将现场构建。`);
    return false;
  }
}
async function prepareModuleBundle(kind: "workbench" | "harness" | "science", label: string, scriptName: string) {
  const name = `${kind}-${version}`;
  const dir = join(preview ?? staging, kind);
  const files = !preview && await remoteFileExists(`${name}.sig.json`) ? [] : [".js", ".css", ".sig.json"].map(suffix => join(dir, `${name}${suffix}`));
  if (files.length && signPrepared(kind, join(dir, `${name}.sig.json`), { [`${kind}.js`]: files[0]!, [`${kind}.css`]: files[1]! })) {
    console.log(`复用提前构建的${label} ${name}。`);
  } else if (files.length) {
    await $`bun run ${join(projectDir, "apps/desktop/shell/scripts", scriptName)} ${dir}`
      .env({ ...buildEnvironment(), ...signingEnv, CODA_PREBUILD_ONLY: "", appVersion: version });
  } else {
    console.log(`线上已有 ${name}，本次不重新上传${label}。`);
  }
  return files;
}
const workbenchFiles = isStandalone ? [] : await prepareModuleBundle("workbench", "工作台", "packWorkbench.ts");
const harnessFiles = isStandalone ? [] : await prepareModuleBundle("harness", "Harness", "packHarness.ts");
const scienceFiles = isStandalone ? [] : await prepareModuleBundle("science", "Science", "packScience.ts");
// 可选远端助手（H2b）：两个 musl 静态二进制与一份签名声明，与模块包同样按需下载，随同版本发布。
async function prepareHarnessAgent() {
  const name = `harnessAgent-${version}`;
  const dir = join(preview ?? staging, "harnessAgent");
  const files = !preview && await remoteFileExists(`${name}.sig.json`) ? [] : [`${name}-linuxX64`, `${name}-linuxArm64`, `${name}.sig.json`].map(file => join(dir, file));
  if (files.length && signPrepared("harnessAgent", files[2]!, { linuxX64: files[0]!, linuxArm64: files[1]! })) {
    console.log(`复用提前构建的远端助手 ${name}。`);
  } else if (files.length) {
    await $`bun run ${join(projectDir, "apps/desktop/shell/scripts/packHarnessAgent.ts")} ${dir}`
      .env({ ...buildEnvironment(), ...signingEnv, CODA_PREBUILD_ONLY: "", appVersion: version });
  } else {
    console.log(`线上已有 ${name}，本次不重新上传远端助手。`);
  }
  return files;
}
const harnessAgentFiles = isStandalone ? [] : await prepareHarnessAgent();

// SHA256SUMS 覆盖 Release 里的全部安装包，格式与 sha256sum -c 兼容；补发平台时保留已有条目。
const sumsPath = join(staging, "SHA256SUMS");
const installers = platforms.flatMap(platform => platform.installers.map(installer => join(platform.dir, installer)));
// 先查询是否已有同版本 Release，补发平台时保留已写入的校验和与桌面手动重装说明。
type ReleaseAsset = { name: string; apiUrl: string; state: string; digest?: string };
const existing = (() => {
  if (!repo) return undefined;
  try {
    return JSON.parse(gh(["release", "view", tag, "--json", "isDraft,body,assets"], { repo })) as { isDraft: boolean; body?: string; assets: ReleaseAsset[] };
  } catch (error) {
    if (/release not found/i.test(String((error as { stderr?: unknown }).stderr ?? ""))) return undefined;
    throw error;
  }
})();
const publishedSums = new Map<string, string>();
// 已有校验和却读不到时停止，不能用只含本次平台的文件盖掉其余平台的条目。
const previousSums = existing?.assets.find(asset => asset.name === "SHA256SUMS");
if (repo && previousSums) {
  for (const line of gh(["release", "download", tag, "--pattern", "SHA256SUMS", "--output", "-"], { repo }).split("\n")) {
    const match = /^([0-9a-f]{64}) {2}(\S+)$/.exec(line);
    if (!match || publishedSums.has(match[2]!)) throw new Error(`${tag} 已有校验和格式无效或重复`);
    publishedSums.set(match[2]!, match[1]!);
  }
}
const sums = new Map(publishedSums);
for (const path of installers) sums.set(basename(path), await sha256File(path));
// 草稿随时可能公开。已有安装包按摘要复用，同名不同内容一律停止。
const present = new Set<string>();
if (existing) {
  for (const asset of existing.assets) {
    if (asset.name === "SHA256SUMS") continue;
    if (!asset.digest?.match(/^sha256:[a-f0-9]{64}$/) || asset.state !== "uploaded") {
      throw new Error(`${tag} 已有附件 ${asset.name} 的摘要或状态无效`);
    }
    const digest = asset.digest.slice(7);
    if (sums.has(asset.name) && sums.get(asset.name) !== digest) {
      throw new Error(`${tag} 同名安装包 ${asset.name} 内容不同，请使用新版本号。`);
    }
    sums.set(asset.name, digest);
    present.add(asset.name);
  }
}
const missingInstallers = installers.filter(path => !present.has(basename(path)));
const sumsChanged = !previousSums || sums.size !== publishedSums.size || [...sums].some(([name, sha]) => publishedSums.get(name) !== sha);
writeAtomicSync(sumsPath, [...sums].map(([name, hash]) => `${hash}  ${name}`).join("\n") + "\n");

const all = platforms.flatMap(p => p.files.map(name => join(p.dir, name)));
const isManifest = (path: string) => path.endsWith("-tauri-update.json");
const isSignature = (path: string) => path.endsWith("-tauri-update.sig.json");
const moduleFiles = [...workbenchFiles, ...harnessFiles, ...scienceFiles, ...harnessAgentFiles];
const beforeManifest = [
  ...all.filter(path => !isManifest(path) && !isSignature(path)),
  ...moduleFiles.filter(path => !path.endsWith(".sig.json")),
  ...moduleFiles.filter(path => path.endsWith(".sig.json")),
  ...all.filter(isSignature),
];
if (preview) {
  const desktop = join(preview, "desktop");
  mkdirSync(desktop);
  for (const path of [...beforeManifest, ...all.filter(isManifest)]) copyFileSync(path, join(desktop, basename(path)), constants.COPYFILE_EXCL);
  for (const path of installers) copyFileSync(path, join(staging, basename(path)), constants.COPYFILE_EXCL);
  console.log(`本機預演完成：更新源 ${desktop}，安裝包及 SHA256SUMS 在 ${staging}；未發布。`);
  process.exit(0);
}
if (!config || !repo) throw new Error("缺少發布設定");
const { accessKeyId, secretAccessKey, s3Endpoint, bucket, prefix, mirrorRepo } = config;
const existingHasManualReinstall = existing?.body?.includes(manualReinstallMarker) ?? false;
const manualReinstallNotice = existingHasManualReinstall
  || platforms.some(p => p.layoutVersion === nativeLayout && remoteLayouts.has(p.manifest) && remoteLayouts.get(p.manifest) !== nativeLayout);
// 向已公开的版本追加平台时沿用现有说明：各平台分批发布不反复改写，人工更正过的内容也不被覆盖。
const publishedBody = existing && !existing.isDraft ? existing.body?.trim() : undefined;
const reuseNotes = publishedBody && !manualReinstallNotice && !publishedBody.includes(pendingMarker);
const notes: ReleaseNotes = reuseNotes ? { body: `${publishedBody}\n`, bodyWithoutNotice: `${publishedBody}\n`, complete: true } : await writeNotes({
  repo, version, commit, selected, publishedBody,
  buildMarker: "<!-- build:selfBuild -->", manualReinstallNotice, product, tag });
const notesPath = join(staging, "releaseNotes.md");
writeAtomicSync(notesPath, notes.body);
// 桌面“更新已就绪”弹窗读取同版本说明：各平台共用一份，只进 R2；保留中文分段标记，由宿主按界面语言取英文或中文部分。
const publishDesktopNotes = !publishedBody || notes.complete;
const desktopNotesPath = join(staging, isStandalone ? `coda-${product}-${version}-notes.md` : `coda-${version}-notes.md`);
writeAtomicSync(desktopNotesPath, `${notes.bodyWithoutNotice.replace(/<!--(?! lang:zh -->)[\s\S]*?-->/g, "").trim()}\n`);

await assertRemoteNotNewer(version, manifests, builds, digests, undefined, product);

// 先建草稿：R2 上传失败时不会出现缺文件的公开发布。
if (existing) {
  if (missingInstallers.length) {
    gh(["release", "upload", tag, ...missingInstallers], { repo });
  }
  if (sumsChanged) {
    // 只替换本次读到的校验和。并发发布换过附件后，原 ID 失效即停止。
    if (previousSums) {
      const id = previousSums.apiUrl.match(/\/releases\/assets\/(\d+)$/)?.[1];
      if (!id) throw new Error("无法确认原校验和附件");
      gh(["api", "--method", "DELETE", `repos/${repo}/releases/assets/${id}`]);
    }
    gh(["release", "upload", tag, sumsPath], { repo });
  }
  if (notes.body.trim() !== publishedBody) gh(["release", "edit", tag, "--notes-file", notesPath], { repo });
} else {
  gh(["release", "create", tag, ...installers, sumsPath, "--draft", "--target", commit, "--title", releaseTitle,
    "--notes-file", notesPath, ...(!isStable(version) ? ["--prerelease"] : [])], { repo });
}

// 主更新源：先安装包、完整包、补丁与模块包（工作台、Harness 与 Science），再签名，最后切换清单；旧补丁保留供多跳升级。
// 模块包签名先于平台清单就位，升级到这个版本的客户端总能下载到对应的模块包；GitHub 备源不含模块包。
const runUpload = promisify(execFile);
async function upload(path: string, cacheControl: string, name = basename(path), condition?: string) {
  const env = { ...buildEnvironment(), RCLONE_S3_ACCESS_KEY_ID: accessKeyId, RCLONE_S3_SECRET_ACCESS_KEY: secretAccessKey };
  await runUpload("rclone", ["copyto", path, `:s3:${bucket}/${prefix}${name}`,
    "--s3-provider", "Cloudflare", "--s3-endpoint", s3Endpoint,
    "--s3-no-check-bucket", "--header-upload", `Cache-Control: ${cacheControl}`,
    ...(condition ? ["--header-upload", condition, "--ignore-times"] : []),
    ...(/-tauri-\d+\.\d+\.\d+.*-[a-f0-9]{32}\.tar\.zst$/.test(name) ? ["--immutable", "--checksum"] : []),
    "--retries", "3", "--low-level-retries", "10", "--quiet"], { env });
  console.log(`已上传 ${name}`);
}

// 每组最多三路。某个文件失败时等待同批结束，避免上次写入越过下一次发布。
async function uploadGroup(paths: string[], policy: string) {
  for (let index = 0; index < paths.length; index += 3) {
    const results = await Promise.allSettled(paths.slice(index, index + 3).map(path => upload(path, policy)));
    for (const result of results) if (result.status === "rejected") throw result.reason;
  }
}

if (publishDesktopNotes) await upload(desktopNotesPath, "no-cache");
const macInstaller = installers.find(path => path.endsWith(".dmg"));
if (macInstaller) await upload(macInstaller, "no-cache", `${profile.slug}-${version}-macos-arm64.dmg`);
await uploadGroup(beforeManifest.filter(path => !path.endsWith(".sig.json") && path !== macInstaller), "no-cache");
await uploadGroup(moduleFiles.filter(path => path.endsWith(".sig.json")), "no-store");
if (!isStandalone) await verifyOnlineModules(version);
await assertRemoteNotNewer(version, manifests, builds, digests, undefined, product);
// 兼容旧版下载地址和分离签名。新版清单引用不可变归档并自带同一份签名。
if (macInstaller) await upload(macInstaller, "no-cache");
for (const path of all.filter(isManifest)) {
  const name = basename(path);
  const signature = path.replace(/\.json$/, ".sig.json");
  const signatureName = basename(signature);
  const base = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").replace(/\/+$/, "");
  const current = await fetch(`${base}/${signatureName}?t=${Date.now()}`, {
    method: "HEAD", headers: { "Accept-Encoding": "identity" }, redirect: "error", signal: AbortSignal.timeout(30_000),
  });
  const etag = current.headers.get("etag");
  if (current.status !== 404 && (current.status !== 200 || !etag)) throw new Error(`无法确认 ${signatureName} 的当前状态`);
  const conditions = new Map<string, string>();
  await assertRemoteNotNewer(version, [name], builds, digests, conditions, product);
  await upload(signature, "no-store", signatureName, current.status === 404 ? "If-None-Match: *" : `If-Match: ${etag}`);
  await upload(path, "no-store", name, conditions.get(name));
}

// 独立 App 不覆盖 Coda Bot 主线的 GitHub latest。
const makeLatest = isStandalone ? false : shouldBeLatest(repo, version, complete, { stableOnly: true });
gh(["release", "edit", tag, "--draft=false", `--latest=${makeLatest}`], { repo });
await verifyPublished(repo, tag, product, version, selected, builds);
if (!isStandalone) keepLatestOnNewest(repo);
console.log(`GitHub Release ${tag} 已公开${makeLatest ? "并设为 latest" : ""}`);

// GitHub 备源经 releases/latest/download 读取，只同步全平台版本，latest 只给最高版本（独立 App 不设 latest）。
if (!mirrorRepo) {
  console.warn("未配置 CODA_UPDATE_GITHUB_REPOSITORY，本次不发布 GitHub 备源。");
} else if (!complete) {
  console.warn("本次只发布部分平台，GitHub 备源不更新。");
} else {
  const mirrorEnv = { ...process.env, GH_TOKEN: process.env.CODA_UPDATE_GITHUB_TOKEN! };
  const mirrorGh = (args: string[]) => execFileSync("gh", [...args, "--repo", mirrorRepo], { env: mirrorEnv, stdio: "inherit" });
  let mirror: { isDraft: boolean; assets: ReleaseAsset[] } | undefined;
  try {
    mirror = JSON.parse(withToken(mirrorEnv.GH_TOKEN, () => gh(["release", "view", tag, "--json", "isDraft,assets"], { repo: mirrorRepo })));
  } catch (error) {
    if (!/release not found/i.test(String((error as { stderr?: unknown }).stderr ?? ""))) throw error;
  }
  if (!mirror) mirrorGh(["release", "create", tag, ...all, "--title", releaseTitle, "--notes-file", notesPath, "--draft"]);
  else {
    const missing: string[] = [];
    for (const path of all) {
      const asset = mirror.assets.find(asset => asset.name === basename(path));
      if (!asset && mirror.isDraft) missing.push(path);
      else if (asset?.state !== "uploaded" || asset.digest !== `sha256:${await sha256File(path)}`) {
        throw new Error(`备源的 ${basename(path)} 与当前产物不一致`);
      }
    }
    if (missing.length) mirrorGh(["release", "upload", tag, ...missing]);
  }
  const mirrorLatest = isStandalone ? false : withToken(mirrorEnv.GH_TOKEN, () => shouldBeLatest(mirrorRepo, version, true, { stableOnly: false }));
  mirrorGh(["release", "edit", tag, "--draft=false", `--latest=${mirrorLatest}`]);
  if (!isStandalone) withToken(mirrorEnv.GH_TOKEN, () => keepLatestOnNewest(mirrorRepo, true));
}

if (!notes.complete) reportMissingNotes(repo, tag, notes.reason ?? "未知原因");
const uploadedCount = beforeManifest.length + all.filter(isManifest).length + Number(publishDesktopNotes) + Number(!!macInstaller);
console.log(`完成：${tag}，${uploadedCount} 个文件已上传 s3://${bucket}/${prefix}`);

function withToken<T>(token: string, run: () => T) {
  const previous = process.env.GH_TOKEN;
  process.env.GH_TOKEN = token;
  try {
    return run();
  } finally {
    if (previous === undefined) delete process.env.GH_TOKEN;
    else process.env.GH_TOKEN = previous;
  }
}
