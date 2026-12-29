import type { HarnessAccountQuota, HarnessKernelId, HarnessQuotaBucket, HarnessQuotaGroup } from "@coda/contracts/harnessAcp";

export type QuotaKernel = Extract<HarnessKernelId, "acp:agy" | "acp:codex" | "tui:agy" | "tui:claudeCode">;
export type QuotaTone = "normal" | "warning" | "danger" | "muted";

/** 弹层里的一行额度，`percent` 为空表示没读到或未启用。 */
export interface QuotaRow {
  label: string;
  percent: number | null;
  tone: QuotaTone;
  value: string;
  detail: string;
}

export interface QuotaSection {
  title: string;
  description?: string;
  rows: QuotaRow[];
}

export interface QuotaPillSummary {
  percent: number;
  tone: QuotaTone;
  bucketName: string;
  groupName: string;
}

const groupLabelMap: Record<string, string> = {
  "gemini models": "Gemini 模型",
  "claude and gpt models": "Claude 与 GPT 模型",
};

const bucketLabelMap: Record<string, string> = {
  "five hour limit remaining": "5 小时窗口",
  "weekly limit remaining": "每周限额",
  "current session": "5 小时窗口",
  "current week": "每周限额",
  "current week (all models)": "每周限额（全部模型）",
  "current week (sonnet only)": "每周限额（Sonnet）",
  "current week (opus only)": "每周限额（Opus）",
  "extra usage": "额外用量",
  "usage credits": "额外用量",
};

const readableLabelRe = /[\p{L}\p{N}]/u;

function fallbackWindowLabel(window: string): string {
  if (window === "5h") return "5 小时窗口";
  if (window === "weekly") return "每周限额";
  if (window === "extra") return "额外用量";
  return "额度窗口";
}

export function formatGroupName(name: string): string {
  const key = name.trim().toLowerCase();
  return groupLabelMap[key] ?? name;
}

export function formatBucketName(bucket: HarnessQuotaBucket): string {
  const raw = bucket.name.trim();
  const key = raw.toLowerCase();
  if (bucketLabelMap[key]) return bucketLabelMap[key];
  if (/^current week\s*\((.+)\)$/i.test(raw)) {
    const inner = raw
      .replace(/^current week\s*\((.+)\)$/i, "$1")
      .trim()
      .replace(/\s+only$/i, "");
    return `每周限额（${inner}）`;
  }
  if (!readableLabelRe.test(raw)) {
    return fallbackWindowLabel(bucket.window);
  }
  return raw;
}

export function remainingPercentOf(bucket: HarnessQuotaBucket): number | null {
  if (bucket.disabled) return null;
  if (typeof bucket.remainingFraction === "number" && Number.isFinite(bucket.remainingFraction)) {
    return Math.min(1, Math.max(0, bucket.remainingFraction)) * 100;
  }
  if (typeof bucket.usedPercent === "number" && Number.isFinite(bucket.usedPercent)) {
    return Math.min(100, Math.max(0, 100 - bucket.usedPercent));
  }
  return null;
}

export function formatPercent(percent: number): string {
  if (percent > 0 && percent < 1) return "<1%";
  if (percent > 99 && percent < 100) return ">99%";
  return `${Math.round(percent)}%`;
}

export function bucketTone(bucket: HarnessQuotaBucket): QuotaTone {
  if (bucket.disabled) return "muted";
  const rem = remainingPercentOf(bucket);
  if (rem === null) return "muted";
  if (rem <= 5) return "danger";
  if (rem <= 20) return "warning";
  return "normal";
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatLocalClock(ms: number, nowMs: number): string {
  const target = new Date(ms);
  const now = new Date(nowMs);
  const clock = `${pad2(target.getHours())}:${pad2(target.getMinutes())}`;
  const sameDay =
    target.getFullYear() === now.getFullYear() &&
    target.getMonth() === now.getMonth() &&
    target.getDate() === now.getDate();
  if (sameDay) return clock;
  return `${target.getMonth() + 1}/${target.getDate()} ${clock}`;
}

export function formatResetLabel(bucket: HarnessQuotaBucket, nowMs = Date.now()): string {
  if (bucket.resetTime) {
    const ms = Date.parse(bucket.resetTime);
    if (Number.isFinite(ms)) {
      const diffMs = ms - nowMs;
      if (diffMs <= 0) return "重置时间已过，请刷新";
      if (diffMs <= 60_000) return "即将重置";
      const totalMins = Math.ceil(diffMs / 60_000);
      const days = Math.floor(totalMins / (60 * 24));
      const hours = Math.floor((totalMins % (60 * 24)) / 60);
      const mins = totalMins % 60;
      const clock = formatLocalClock(ms, nowMs);
      if (days > 0) {
        return hours > 0 ? `${days} 天 ${hours} 小时后重置 · ${clock}` : `${days} 天后重置 · ${clock}`;
      }
      if (hours > 0) {
        return mins > 0 ? `${hours} 小时 ${mins} 分钟后重置 · ${clock}` : `${hours} 小时后重置 · ${clock}`;
      }
      return `${mins} 分钟后重置 · ${clock}`;
    }
  }
  if (bucket.resetText) {
    return bucket.resetText.replace(/^(?:resets|refreshes|renews)\s+/i, "重置于 ");
  }
  return "";
}

const claudeResetRe = /^resets (?:([a-z]{3})[a-z]* (\d{1,2})(?:,| at)? )?(\d{1,2})(?::(\d{2}))?(am|pm) \((.+)\)$/i;
const monthKeys = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/** 把「Resets Dec 30, 9am (Europe/Paris)」换成时间：读取之后第一次到这个钟点。认不出时返回空。 */
function claudeResetTime(bucket: HarnessQuotaBucket, fetchedAt: number): string | undefined {
  const match = claudeResetRe.exec(bucket.resetText ?? "");
  if (!match) return undefined;
  const [, month, day, hour, minute, half, timeZone] = match;
  try {
    // 该时区的钟面时间，按 UTC 存，便于加减。
    const wall = (ms: number) => Date.parse(`${new Date(ms).toLocaleString("sv-SE", { timeZone }).replace(" ", "T")}Z`);
    const today = new Date(wall(fetchedAt));
    const at = (addYears: number, addDays: number) => {
      const target = Date.UTC(
        today.getUTCFullYear() + addYears,
        month ? monthKeys.indexOf(month.toLowerCase()) : today.getUTCMonth(),
        (month ? Number(day) : today.getUTCDate()) + addDays,
        (Number(hour) % 12) + (half?.toLowerCase() === "pm" ? 12 : 0),
        Number(minute ?? 0),
      );
      const guess = target - (wall(target) - target);
      return target - (wall(guess) - guess);
    };
    // 面板只精确到分钟，刚过一分钟内仍算这一次。5 小时窗口最多 5 小时后重置，下一次要更久的就是已经过了（多留一小时给时钟差）。
    const oldest = fetchedAt - (bucket.window === "5h" ? 18 * 3_600_000 : 60_000);
    const next = (month ? [at(0, 0), at(1, 0)] : [at(0, -1), at(0, 0), at(0, 1)]).find(time => time > oldest);
    return next === undefined ? undefined : new Date(next).toISOString();
  } catch {
    return undefined;
  }
}

/** Claude Code 只给一句重置说明，补上 `resetTime` 后与其他内核用同一种倒计时。 */
export function withResetTimes(quota: HarnessAccountQuota): HarnessAccountQuota {
  return {
    ...quota,
    groups: quota.groups.map(group => ({
      ...group,
      buckets: group.buckets.map(bucket => bucket.resetTime || !bucket.resetText
        ? bucket
        : { ...bucket, resetTime: claudeResetTime(bucket, quota.fetchedAt) }),
    })),
  };
}

export function formatFetchedAt(fetchedAt: number, nowMs = Date.now()): string {
  if (!fetchedAt) return "";
  const diffSec = Math.max(0, Math.floor((nowMs - fetchedAt) / 1000));
  if (diffSec < 15) return "刚刚更新";
  if (diffSec < 60) return `${diffSec} 秒前更新`;
  return `更新于 ${formatLocalClock(fetchedAt, nowMs)}`;
}

export function preferGroupForModel(
  groups: readonly HarnessQuotaGroup[],
  source: string,
  activeModel: string,
): HarnessQuotaGroup | undefined {
  if (!groups.length) return undefined;
  const lower = activeModel.trim().toLowerCase();
  if (source === "acp:agy" || source === "tui:agy") {
    const family = /claude|opus|sonnet|haiku/.test(lower) ? "claude" : lower.includes("gpt") ? "gpt" : "gemini";
    return groups.find(group => group.name.toLowerCase().includes(family)) ?? groups[0];
  }
  if (source === "acp:codex") {
    return groups.find(group => lower && group.name.toLowerCase() === lower)
      ?? groups.find(group => /^codex(?: 额度)?$/i.test(group.name))
      ?? groups[0];
  }
  return groups[0];
}

/** 挑出最适合展示在顶栏紧凑胶囊里的关键额度百分比（按当前模型分组取最紧窗口）。 */
export function primaryPillSummary(
  quota: HarnessAccountQuota | null | undefined,
  activeModel = "",
): QuotaPillSummary | null {
  if (!quota || !quota.groups.length) return null;
  const preferred = preferGroupForModel(quota.groups, quota.source, activeModel);
  if (!preferred) return null;
  let chosen: { bucket: HarnessQuotaBucket; rem: number } | undefined;
  for (const bucket of preferred.buckets) {
    if (bucket.window === "extra") continue;
    if (quota.source === "tui:claudeCode") {
      const family = bucket.name.match(/sonnet|opus|haiku/i)?.[0];
      if (family && !activeModel.toLowerCase().includes(family.toLowerCase())) continue;
    }
    const rem = remainingPercentOf(bucket);
    if (rem !== null && (!chosen || rem < chosen.rem)) chosen = { bucket, rem };
  }
  if (!chosen) return null;
  return {
    percent: chosen.rem,
    tone: bucketTone(chosen.bucket),
    bucketName: formatBucketName(chosen.bucket),
    groupName: formatGroupName(preferred.name),
  };
}

type QuotaSlot = [label: string, takes: (bucket: HarnessQuotaBucket) => boolean];
interface QuotaLayoutSection {
  title: string;
  pick: (groups: readonly HarnessQuotaGroup[]) => HarnessQuotaGroup | undefined;
  slots: QuotaSlot[];
}

const isPerModel = (bucket: HarnessQuotaBucket) => /^current week\s*\((?!all models\))/i.test(bucket.name.trim());
const fiveHourSlot: QuotaSlot = ["5 小时窗口", bucket => bucket.window === "5h"];
const windowSlots: QuotaSlot[] = [fiveHourSlot, ["每周限额", bucket => bucket.window === "weekly"]];
const agyLayout: QuotaLayoutSection[] = [
  { title: "Gemini 模型", pick: groups => groups.find(group => /gemini/i.test(group.name)), slots: windowSlots },
  { title: "Claude 与 GPT 模型", pick: groups => groups.find(group => /claude|gpt/i.test(group.name)), slots: windowSlots },
];

/** 每个内核固定的版式：有哪几行、叫什么、按什么顺序。 */
const quotaLayouts: Record<QuotaKernel, QuotaLayoutSection[]> = {
  "acp:agy": agyLayout,
  "tui:agy": agyLayout,
  "acp:codex": [{
    title: "",
    pick: groups => groups.find(group => /^codex(?: 额度)?$/i.test(group.name)),
    slots: windowSlots,
  }],
  "tui:claudeCode": [{
    title: "",
    pick: groups => groups[0],
    slots: [
      fiveHourSlot,
      ["每周限额（全部模型）", bucket => bucket.window === "weekly" && !isPerModel(bucket)],
      ["每周限额（单个模型）", isPerModel],
    ],
  }],
};

function quotaRow(bucket: HarnessQuotaBucket, nowMs: number): QuotaRow {
  const percent = remainingPercentOf(bucket);
  return {
    label: formatBucketName(bucket),
    percent,
    tone: bucketTone(bucket),
    value: percent === null ? (bucket.disabled ? "未启用" : "—") : `剩余 ${formatPercent(percent)}`,
    detail: [formatResetLabel(bucket, nowMs), bucket.description].filter(Boolean).join(" · "),
  };
}

/**
 * 把读到的额度填进该内核固定的版式。行名、行数和顺序不随每次结果变，没读到的留空。
 * 版式里没有的额度（额外用量、Codex 的其他模型）接在后面，样式相同。
 */
export function quotaSections(kernel: QuotaKernel, quota: HarnessAccountQuota | null, nowMs: number): QuotaSection[] {
  const rest = [...(quota?.groups ?? [])];
  const fixed = quotaLayouts[kernel].map(({ title, pick, slots }) => {
    const group = pick(rest);
    if (group) rest.splice(rest.indexOf(group), 1);
    const buckets = [...(group?.buckets ?? [])];
    const rows = slots.map(([label, takes]): QuotaRow => {
      const index = buckets.findIndex(takes);
      const [bucket] = index < 0 ? [] : buckets.splice(index, 1);
      return bucket ? quotaRow(bucket, nowMs) : { label, percent: null, tone: "muted", value: "—", detail: "" };
    });
    return { title, description: group?.description, rows: [...rows, ...buckets.map(bucket => quotaRow(bucket, nowMs))] };
  });
  const others = rest
    .filter(group => group.buckets.length)
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(group => ({
      title: formatGroupName(group.name),
      description: group.description,
      rows: group.buckets.map(bucket => quotaRow(bucket, nowMs)),
    }));
  return [...fixed, ...others];
}
