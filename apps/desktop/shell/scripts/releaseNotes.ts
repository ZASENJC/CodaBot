// 发布说明：GitHub 署名单独汇总，DeepSeek 只接收按提交类型整理的功能与修复。
// DeepSeek 失败时照常发布，正文退回提交标题并带 <!-- notes:pending --> 标记，同时在仓库唯一的
// 提醒 issue 中留言；之后 `releaseNotes.ts retry` 只补写带该标记的发布。
// 用法：bun apps/desktop/shell/scripts/releaseNotes.ts retry [标签...]
// 环境：DEEPSEEK_API_KEY（或 CODA_DEEPSEEK_API_KEY_FILE）、可选 DEEPSEEK_MODEL / DEEPSEEK_URL；gh 已登录或 GH_TOKEN。
import { readFileSync } from "@coda/file";
import { resolve } from "node:path";
import { desktopProductProfiles, type DesktopAppProduct } from "./desktopConfig";
import { compareVersions, currentRepo, gh, git, listReleases, targetNames, targetsForProduct, versionPattern, type ReleaseInfo, type TargetName } from "./releaseShared";

const zhMarker = "<!-- lang:zh -->";
export const pendingMarker = "<!-- notes:pending -->";
export const manualReinstallMarker = "<!-- notice:manualReinstall -->";
const manualReinstallEn = [
  "> **Major Breaking Update · Clean Reinstall Recommended**",
  ">",
  "> This is a major breaking release: the desktop client has been rebuilt on a pure Rust + Tauri native host (removing the legacy runtime) and cannot be upgraded via in-app auto-update from earlier versions. **We strongly recommend uninstalling the previous version first, then downloading and installing the full installer from this release** (standard uninstall keeps your local data and workspaces; on Windows, leave \"Also delete user data\" unchecked). In-app auto-update will work normally again starting from subsequent `0.1.x` releases.",
  ">",
  "> **Agent Kernel Switch & Conversation Migration**",
  ">",
  "> The conversation kernel has been switched from legacy `pi` to the native Rust kernel `codacli`, and the session format has been upgraded to **Coda v2**:",
  "> - After installing this release, your existing Coda and workspace conversations remain listed and viewable; continuing an older conversation automatically performs a lossless conversion to Coda v2 first.",
  "> - To migrate all legacy conversations on this device at once, open **Settings -> About -> Developer Options -> Convert Legacy Sessions** and click **Convert All**.",
  "> - Original session files are verified before conversion and backed up automatically. In rare cases where a legacy session contains entries that cannot be losslessly replayed (such as unsupported legacy system prompt segments, tool declarations, or legacy user image attachment records), the original file is left untouched in read-only mode for viewing, and you can start a new conversation to continue.",
].join("\n");
const manualReinstallZh = [
  "> **大版本破坏性更新 · 建议卸载重装**",
  ">",
  "> 本版本为架构级破坏性更新：桌面端全面重构为纯 Rust + Tauri 原生宿主（不再依赖旧版运行环境），无法从旧版本通过应用内自动更新升级。**强烈建议先卸载旧版客户端，再从本页下载完整安装包重新安装**（常规卸载默认保留本地数据目录与工作区；Windows 卸载时请勿勾选「同时删除用户数据」）。重装完成后，后续 `0.1.x` 版本将恢复应用内自动更新。",
  ">",
  "> **内核更换与历史对话迁移说明**",
  ">",
  "> 本版本已将对话内核由旧版 `pi` 全面切换为自研原生 Rust 内核 `codacli`，会话存储格式升级为 **Coda v2**：",
  "> - 安装新版后，原有的 Coda 与工作区历史会话仍可正常列出与浏览；直接打开并续聊旧会话时，系统会自动先将其无损转换为 Coda v2。",
  "> - 如需一次性迁移本机全部历史会话，请前往 **「设置 → 关于 → 开发者选项 → 转换旧会话」** 点击 **「一键转换」**。",
  "> - 转换前会完整校验源文件并自动保留原始备份文件；极少数包含旧版不兼容记录（如无法回放的旧系统提示分段、工具声明或旧用户图片附件记录）的会话不会破坏原文件，将保持只读供查阅，新建会话即可继续对话。",
].join("\n");
const issueTitle = "发布说明未生成中英文版本";
const stripEmoji = (text: string) => text.replace(/[\p{Extended_Pictographic}\u{FE0F}\u{200D}]/gu, "").replace(/[ \t]{2,}/g, " ").trim();

type Sections = { features: string[]; fixes: string[] };

// 上一版：所选平台中最早的上一次发布，单平台发布也不漏掉该平台没发过的改动。
function previousRef(repo: string, tag: string, selected: TargetName[], commit: string, product: DesktopAppProduct) {
  const releases = listReleases(repo);
  const productTargets = targetsForProduct(product);
  // 补写历史版本时跳过后续发布，不能拿更新的标签作为起点。
  const prefix = product === "bot" ? "v" : `${product}-v`;
  const version = tag.slice(prefix.length);
  const tagMatches = (releaseTag: string) => {
    const candidate = releaseTag.slice(prefix.length);
    return releaseTag.startsWith(prefix) && versionPattern.test(candidate) && compareVersions(candidate, version) < 0;
  };
  // 主产品分批发布时追加的平台沿用首份说明，补写也要使用相同的三端范围。
  const platforms = product === "bot" ? targetNames : selected;
  const previous = platforms
    .map(name => releases.find(r => !r.draft && r.tag !== tag && tagMatches(r.tag) && r.assets.some(productTargets[name].isInstaller)))
    .filter((r): r is ReleaseInfo => Boolean(r))
    .sort((a, b) => Date.parse(a.createdAt) - Date.parse(b.createdAt))[0];
  if (previous) {
    if (git("tag", "--list", previous.tag)) return git("rev-list", "-n", "1", previous.tag);
    // 发布机有完整历史但不一定拉取了上次发布的标签。
    const sha = gh(["api", `repos/${repo}/commits/${previous.tag}`, "-q", ".sha"]);
    if (!/^[0-9a-f]{40}$/.test(sha)) throw new Error("无法确认上版提交");
    return sha;
  }
  // 无可用发布记录时只回退到更早版本，避开本次升版后的修复提交。
  const bumps = git("log", commit, "--grep=^chore.*推进版本至", "--format=%H %s");
  for (const line of bumps.split("\n")) {
    const match = /^([0-9a-f]{40}) .*推进版本至\s+v?(\S+)/.exec(line);
    if (match && versionPattern.test(match[2]) && compareVersions(match[2], version) < 0) return match[1];
  }
  return "";
}

type Commit = { sha: string; subject: string };
type Authors = {
  nodes: { user: { login: string } | null }[];
  pageInfo: { hasNextPage: boolean; endCursor: string | null };
};

// 按本地发布区间的完整 SHA 批量取 GitHub 署名，包含共同作者。发布账号可能与仓库所有者不同。
function commitAuthors(repo: string, commits: Commit[]) {
  const [owner, name] = repo.split("/");
  const contributors = new Map<string, { login: string; commits: number; scopes: Set<string> }>();
  const unlinked = new Set<string>();
  const batchSize = 40;
  for (let offset = 0; offset < commits.length; offset += batchSize) {
    const batch = commits.slice(offset, offset + batchSize);
    const seen = batch.map(() => new Set<string>());
    let pages = batch.map((commit, index) => ({ commit, index, cursor: "" }));
    while (pages.length) {
      const fields = pages.map(({ commit, index, cursor }) =>
        `c${index}:object(oid:"${commit.sha}") { ... on Commit {
          authors(first:100, after:${JSON.stringify(cursor || null)}) { nodes { user { login } } pageInfo { hasNextPage endCursor } }
        } }`
      );
      const query = `query($owner:String!, $name:String!) { repository(owner:$owner, name:$name) { ${fields.join("\n")} } }`;
      const result: Record<string, { authors: Authors }> = JSON.parse(gh([
        "api", "graphql", "-f", `owner=${owner}`, "-f", `name=${name}`, "-f", `query=${query}`, "-q", ".data.repository",
      ]));
      const next: typeof pages = [];
      for (const { commit, index, cursor } of pages) {
        const { nodes, pageInfo } = result[`c${index}`].authors;
        if (!nodes.length) throw new Error("GitHub 未返回提交作者");
        for (const actor of nodes) {
          const login = actor.user?.login;
          if (!login) {
            unlinked.add(commit.sha);
            continue;
          }
          const key = login.toLowerCase();
          if (key === owner.toLowerCase() || key.endsWith("[bot]") || seen[index].has(key)) continue;
          seen[index].add(key);
          const entry = contributors.get(key) ?? { login, commits: 0, scopes: new Set<string>() };
          entry.commits++;
          const scope = /^(?:feat|fix|perf|refactor)\(([a-z][a-z0-9-]*)\)!?:/i.exec(commit.subject)?.[1];
          if (scope) entry.scopes.add(scope);
          contributors.set(key, entry);
        }
        if (pageInfo.hasNextPage) {
          if (!pageInfo.endCursor || pageInfo.endCursor === cursor) throw new Error("GitHub 作者分页异常");
          next.push({ commit, index, cursor: pageInfo.endCursor });
        }
      }
      pages = next;
    }
  }

  const en: string[] = [], zh: string[] = [];
  for (const { login, commits, scopes } of contributors.values()) {
    const areas = [...scopes].map(scope => `\`${scope}\``);
    en.push(`- Thanks to @${login} for ${commits} ${commits === 1 ? "commit" : "commits"}${areas.length ? ` in ${areas.join(", ")}` : ""}.`);
    zh.push(`- 感谢 @${login} 贡献的 ${commits} 个提交${areas.length ? `，涉及 ${areas.join("、")}` : ""}。`);
  }
  if (unlinked.size) {
    const refs = [...unlinked].map(sha => sha.slice(0, 9)).join(", ");
    en.push(`- Thanks also to the authors without linked GitHub accounts on commits ${refs}.`);
    zh.push(`- 也感谢以下提交中尚未关联 GitHub 账号的作者：${refs}。`);
  }
  return {
    en: en.length ? ["### Contributors", "", ...en].join("\n") : "",
    zh: zh.length ? ["### 贡献者", "", ...zh].join("\n") : "",
  };
}

function collectSections(commits: Commit[]): Sections {
  const features: string[] = [], fixes: string[] = [], fallbacks: string[] = [];
  for (const { subject: raw } of commits) {
    if (!raw) continue;
    const bump = /^chore(?:\([^)]*\))?:\s*推进版本至\s+\S+(?:\s*并(.+))?$/i.exec(raw);
    if (bump) {
      if (bump[1]) fallbacks.push(bump[1].trim());
      continue;
    }
    const match = /^([a-z]+)(?:\([^)]*\))?!?:\s*(.+)$/i.exec(raw);
    const type = match ? match[1]!.toLowerCase() : "feat";
    const text = (match ? match[2]! : raw).trim();
    if (!text || type === "docs" || type === "test") continue;
    if (type === "fix") fixes.push(text);
    else if (["feat", "perf", "refactor"].includes(type)) features.push(text);
    else fallbacks.push(text);
  }
  if (!features.length && !fixes.length) features.push(...fallbacks);
  return { features, fixes };
}

function render(version: string, sections: Sections, notice?: string, credits?: string, footer?: string) {
  const lines = [`## ${version}`];
  if (notice) lines.push("", notice);
  if (sections.features.length) lines.push("", "### Features", ...sections.features.map(item => `- ${item}`));
  if (sections.fixes.length) lines.push("", "### Bug Fixes", ...sections.fixes.map(item => `- ${item}`));
  if (credits) lines.push("", credits);
  if (footer) lines.push("", footer);
  return lines.join("\n");
}

function deepseekKey() {
  const direct = process.env.DEEPSEEK_API_KEY?.trim();
  if (direct) return direct;
  const path = process.env.CODA_DEEPSEEK_API_KEY_FILE;
  return path ? readFileSync(resolve(path), "utf8").trim() : "";
}

const isList = (value: unknown): value is string[] => Array.isArray(value) && value.every(item => typeof item === "string");

// 一次请求同时拿到英文与中文，按 JSON 返回，由本脚本排版，模型不决定格式。
async function translate(sections: Sections, productName = "Coda Bot"): Promise<{ en: Sections; zh: Sections } | string> {
  const key = deepseekKey();
  if (!key) return "未配置 DEEPSEEK_API_KEY";
  const prompt = [
    `You write release notes for ${productName}, a desktop AI application. Below are this release's changes, taken from commit subjects (mostly Chinese).`,
    "Rewrite them as short, user-facing items. Merge duplicates, drop purely internal ones, keep product names (Coda, Work, Harness, Science, SSO, MCP) as they are, never use emoji.",
    'Reply with JSON only: {"en":{"features":[...],"fixes":[...]},"zh":{"features":[...],"fixes":[...]}} where "zh" is Simplified Chinese with the same items.',
    "",
    JSON.stringify(sections),
  ].join("\n");
  let response: Response;
  try {
    response = await fetch(process.env.DEEPSEEK_URL || "https://api.deepseek.com/chat/completions", {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${key}` },
      body: JSON.stringify({
        model: process.env.DEEPSEEK_MODEL || "deepseek-flash",
        messages: [{ role: "user", content: prompt }],
        response_format: { type: "json_object" },
      }),
      signal: AbortSignal.timeout(300_000),
    });
  } catch (error) {
    return `请求失败：${error instanceof Error ? error.message : String(error)}`;
  }
  const raw = await response.text();
  if (!response.ok) return `HTTP ${response.status}：${raw.slice(0, 500)}`;
  try {
    const content = JSON.parse(raw).choices?.[0]?.message?.content;
    const parsed = JSON.parse(content);
    const parts = [parsed.en, parsed.zh];
    if (!parts.every(part => part && isList(part.features) && isList(part.fixes))) return `返回结构不符：${String(content).slice(0, 500)}`;
    const clean = (part: Sections): Sections => ({ features: part.features.map(stripEmoji).filter(Boolean), fixes: part.fixes.map(stripEmoji).filter(Boolean) });
    const en = clean(parsed.en), zh = clean(parsed.zh);
    if (!en.features.length && !en.fixes.length) return "返回内容为空";
    return { en, zh };
  } catch {
    return `返回内容无法解析：${raw.slice(0, 500)}`;
  }
}

// 对话内核 codacli 的版本与提交，取自 Cargo.lock 锁定的 coda 包。独立 Harness 与 Science 的对话用本机装的内核，
// 链入的 codacli 只负责调用模型，不写这一行。
function embeddedKernel(product: DesktopAppProduct, releaseCommit: string) {
  if (product === "harness" || product === "science") return undefined;
  const lock = Bun.TOML.parse(git("show", `${releaseCommit}:Cargo.lock`)) as { package?: { name: string; version: string; source?: string }[] };
  const entry = lock.package?.find(item => item.name === "coda" && item.source?.startsWith("git+"));
  const commit = /#([0-9a-f]{40})$/.exec(entry?.source ?? "")?.[1]?.slice(0, 8);
  if (!entry || !commit) throw new Error("Cargo.lock 里找不到锁定提交的 coda 包。");
  return {
    en: `Embedded kernel: \`codacli\` ${entry.version} (\`${commit}\`)`,
    zh: `内置内核：\`codacli\` ${entry.version}（\`${commit}\`）`,
  };
}

export type ReleaseNotes = { body: string; bodyWithoutNotice: string; complete: boolean; reason?: string };

// 署名与正文独立生成，任一失败都保留已完成的内容并标记待补。
export async function writeNotes(options: {
  repo: string; version: string; commit: string; selected: TargetName[]; buildMarker: string;
  manualReinstallNotice?: boolean; product?: DesktopAppProduct; tag?: string; publishedBody?: string;
}): Promise<ReleaseNotes> {
  const product = options.product ?? "bot";
  const tag = options.tag ?? (product === "bot" ? `v${options.version}` : `${product}-v${options.version}`);
  let commits: Commit[] = [];
  let credits = { en: "", zh: "" };
  let reason: string | undefined;
  try {
    const from = previousRef(options.repo, tag, options.selected, options.commit, product);
    const range = from ? `${from}..${options.commit}` : options.commit;
    commits = git("log", "--reverse", "--format=%H%x09%P%x09%s", range)
      .split("\n").filter(Boolean).map(line => {
        const [sha, parents, ...subject] = line.split("\t");
        // 合并提交参与署名，功能与修复说明仍取分支原始提交。
        return { sha, subject: parents.includes(" ") ? "" : stripEmoji(subject.join(" ")) };
      });
    credits = commitAuthors(options.repo, commits);
  } catch {
    reason = "本版提交范围或 GitHub 署名查询未完成，需补写发布说明";
    console.warn(reason);
  }
  const sections = collectSections(commits);
  let kernel: ReturnType<typeof embeddedKernel>;
  try {
    kernel = embeddedKernel(product, options.commit);
  } catch {
    reason = [reason, "无法确认本版内核提交，需补写发布说明"].filter(Boolean).join("\n");
  }
  const enNotice = options.manualReinstallNotice ? manualReinstallEn : undefined;
  const zhNotice = options.manualReinstallNotice ? manualReinstallZh : undefined;
  const result = sections.features.length || sections.fixes.length
    ? await translate(sections, desktopProductProfiles[product].name).catch(() => "无法读取翻译配置或响应")
    : { en: sections, zh: sections };
  if (typeof result === "string") {
    console.warn(`DeepSeek 未写出发布说明：${result}`);
    reason = [reason, result].filter(Boolean).join("\n");
  }
  if (reason && options.publishedBody) {
    // 分批发布的旧说明可能已有人手工补全。只补本次必需的重装提示与待补标记。
    let body = options.publishedBody;
    if (options.manualReinstallNotice && !body.includes(manualReinstallMarker)) {
      body = [manualReinstallEn, manualReinstallZh, body, manualReinstallMarker].join("\n\n");
    }
    if (!body.includes(pendingMarker)) body += `\n\n${pendingMarker}`;
    return { body: `${body}\n`, bodyWithoutNotice: options.publishedBody, complete: false, reason };
  }
  const baseMarkers = [options.buildMarker].filter(Boolean);
  const markers = [...baseMarkers, ...(options.manualReinstallNotice ? [manualReinstallMarker] : [])];
  if (reason) {
    baseMarkers.push(pendingMarker);
    markers.push(pendingMarker);
  }
  const compose = (withNotice: boolean) => {
    const en = withNotice ? enNotice : undefined;
    const zh = withNotice ? zhNotice : undefined;
    const footer = withNotice ? markers : baseMarkers;
    if (typeof result !== "string") {
      return [
        render(options.version, result.en, en, credits.en, kernel?.en),
        "", zhMarker, "",
        render(options.version, result.zh, zh, credits.zh, kernel?.zh),
        "", ...footer, "",
      ].join("\n");
    }
    const notice = zh && en ? `${zh}\n\n${en}` : undefined;
    const fallbackKernel = kernel && `${kernel.zh}\n\n${kernel.en}`;
    const thanks = [credits.zh, credits.en].filter(Boolean).join("\n\n");
    return `${render(options.version, sections, notice, thanks, fallbackKernel)}\n\n${footer.join("\n")}\n`;
  };
  return { body: compose(true), bodyWithoutNotice: compose(false), complete: !reason, reason };
}

// 同一个打开的 issue 收集所有失败记录，不为每次发布新开。
export function reportMissingNotes(repo: string, tag: string, reason: string) {
  const message = [
    `${tag} 已发布，发布说明仍有内容待补。`,
    `原因：${reason}`,
    "`insufficient_balance` 表示 DeepSeek 余额不足；未配置时在发布机上设置 `DEEPSEEK_API_KEY` 或 `CODA_DEEPSEEK_API_KEY_FILE`。",
    "恢复后在发布机上运行 `bun apps/desktop/shell/scripts/releaseNotes.ts retry`，只改带 `<!-- notes:pending -->` 标记的发布。",
  ].join("\n\n");
  try {
    const found = gh(["issue", "list", "--state", "open", "--search", `"${issueTitle}" in:title`, "--json", "number,title",
      "-q", `.[] | select(.title == "${issueTitle}") | .number`], { repo }).split("\n")[0];
    if (found) gh(["issue", "comment", found, "--body-file", "-"], { repo, input: message });
    else gh(["issue", "create", "--title", issueTitle, "--body-file", "-"], { repo, input: message });
    console.log(found ? `已在 issue #${found} 留言` : "已新建发布说明提醒 issue");
  } catch (error) {
    console.warn(`提醒 issue 写入失败：${error instanceof Error ? error.message : String(error)}\n${message}`);
  }
}

// 补写只处理待补版本，未完整生成时保留原文。
async function retry(tags: string[]) {
  const repo = currentRepo();
  const releases = listReleases(repo);
  const todo = releases.filter(r => r.body.includes(pendingMarker) && (!tags.length || tags.includes(r.tag)));
  console.log(`待补写：${todo.map(r => r.tag).join(" ") || "无"}`);
  for (const release of todo) {
    const productMatch = /^(work|harness|science)-v(.+)$/.exec(release.tag);
    const product: DesktopAppProduct = (productMatch?.[1] as DesktopAppProduct | undefined) ?? "bot";
    const version = productMatch ? productMatch[2]! : release.tag.slice(1);
    const productTargets = targetsForProduct(product);
    const selected = targetNames.filter(name => release.assets.some(productTargets[name].isInstaller));
    const buildMarker = /<!-- build:\w+ -->/.exec(release.body)?.[0] ?? "";
    const manualReinstallNotice = release.body.includes(manualReinstallMarker);
    const notes = await writeNotes({ repo, version, commit: git("rev-list", "-n", "1", release.tag), selected, buildMarker, manualReinstallNotice, product, tag: release.tag });
    if (!notes.complete) {
      console.warn(`${release.tag}：${notes.reason}；恢复后再运行 retry`);
      return;
    }
    gh(["release", "edit", release.tag, "--notes-file", "-"], { repo, input: notes.body });
    console.log(`${release.tag}：说明已补写`);
  }
}

if (import.meta.main) {
  const [command, ...rest] = process.argv.slice(2);
  if (command !== "retry") throw new Error("用法：bun apps/desktop/shell/scripts/releaseNotes.ts retry [标签...]");
  await retry(rest);
}
