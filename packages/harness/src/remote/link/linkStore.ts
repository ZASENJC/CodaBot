import { computed, reactive, ref, watch } from "vue";
import type { HarnessLinkAuditEntry, HarnessLinkMessage, HarnessLinkStatus, HarnessRemoteEvent, HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";
import type { HarnessRemoteRequestError } from "../../host";
import { isAcpFileKey } from "../../acp/acpSession";
import { errorCode, errorMessage } from "../remoteApi";
import { useSyncStore } from "../sync/syncStore";
import * as api from "./linkApi";

// 远程联调的页面状态（设计 harnessRemoteLinkDesign §3、§9）：由 `GET /link` 与事件流里的 `link.*` 驱动，整页只有一份。
// 远端来信由页面催宿主投递（§9.2）：投到哪个会话、原文和权限都由宿主决定，一个编号只能投一次。
// 联调会话是 Antigravity 时不自动投，等主人在卡片上点「投递」（harnessAcpDesign C-5）。

export type LinkSessionRef = { directory: string; file?: string; title: string };

/** 联调设置里的终端标识，与宿主一致：tmux 终端用会话名（重新接入后终端编号会变），普通终端用编号。 */
export const linkTerminalKey = (item: HarnessRemoteTerminal) => (item.persistence === "tmux" && item.sessionName ? `tmux:${item.sessionName}` : item.terminalId);

const auditMax = 200;
// 投递后等宿主把来信标成「运行中」的时间；过了仍在排队就再投一次
const retryMs = 4000;
// 来信超过这个时间仍投不进去（要先审阅、会话开不了；只是正忙不算）就提示主人
const stuckMs = 3000;
const pumpMs = 1500;

const links = ref<Record<string, HarnessLinkStatus>>({});
const messages = ref<Record<string, HarnessLinkMessage>>({});
const audits = ref<Record<string, HarnessLinkAuditEntry[]>>({});
// 开启 / 设置弹窗与联调面板当前对应的绑定。
const dialogId = ref("");
const panelId = ref("");
// 从中栏远程会话打开弹窗时，它所在的终端：弹窗预先选上；从别处打开时为空。
const dialogTerminalId = ref("");
/** 来信投不进去的原因；`since` 为第一次没投进去的时间。 */
export type LinkHold = { code: string; reason: string; since: number };
const holds = ref<Record<string, LinkHold>>({});
const attempts = new Map<string, number>();
// 投递循环的时钟：让「投不出去超过一会儿」的判断随时间刷新。
const tick = ref(0);
let timer: ReturnType<typeof setInterval> | undefined;

export type LinkHooks = {
  currentSession?: () => LinkSessionRef | null;
  openSession?: (directory: string, file: string) => Promise<boolean>;
  openReview?: (bindingId: string) => void;
  /** 远端来信或其他会话的消息投给了这个会话：页面确保收得到它的回合事件。`returns` 表示这一轮做完会自动交回发起方。 */
  delivered?: (directory: string, file: string, returns?: boolean) => void;
};

// Harness 页面挂载时接入：读取当前会话、切到联调会话、打开待审改动。分屏里可能同时挂着多个 Harness 页面，
// 按挂载顺序登记、用最后挂上的那一页；一页卸载只撤下自己那份，另一页随即接回。
const hooks = reactive<LinkHooks>({});
const hookStack: LinkHooks[] = [];

function applyHooks() {
  const top = hookStack.at(-1);
  hooks.currentSession = top?.currentSession;
  hooks.openSession = top?.openSession;
  hooks.openReview = top?.openReview;
  hooks.delivered = top?.delivered;
}

/** 打开开启 / 设置弹窗；给了终端时预先选上它。 */
function openDialog(bindingId: string, terminalId = "") {
  dialogTerminalId.value = terminalId;
  dialogId.value = bindingId;
}

/** 登记页面的钩子，返回撤下函数（在页面卸载时调用）。 */
function registerHooks(set: LinkHooks) {
  hookStack.push(set);
  applyHooks();
  return () => {
    const index = hookStack.indexOf(set);
    if (index >= 0) hookStack.splice(index, 1);
    applyHooks();
  };
}

// 各绑定的联调会话交给同步层（`syncStore.linkSessions`）：点终端标签时只有终端所在绑定有联调会话，左侧才跳到该会话。
watch(links, current => {
  const next: Record<string, { directory: string; file: string }> = {};
  for (const item of Object.values(current)) {
    const { sessionDirectory, sessionFile } = item.settings;
    if (item.active && sessionDirectory && sessionFile) next[item.bindingId] = { directory: sessionDirectory, file: sessionFile };
  }
  useSyncStore().linkSessions.value = next;
});

const queuedOf = (bindingId: string) => Object.values(messages.value)
  .filter(item => item.bindingId === bindingId && item.state === "queued")
  .sort((a, b) => (a.position ?? 0) - (b.position ?? 0) || a.createdAt - b.createdAt);

function setRecord<T>(target: { value: Record<string, T> }, key: string, value: T | undefined) {
  const { [key]: _old, ...rest } = target.value;
  target.value = value === undefined ? rest : { ...rest, [key]: value };
}

function schedule() {
  const waiting = Object.values(messages.value).some(item => item.state === "queued");
  if (waiting && !timer) timer = setInterval(pump, pumpMs);
  if (!waiting && timer) {
    clearInterval(timer);
    timer = undefined;
  }
}

/** 该联调现在能投的一条：同一联调已有来信在运行时等它结束（宿主也会拒绝并行投递）。 */
function headOf(link: HarnessLinkStatus) {
  if (!link.active || link.paused || !link.settings.sessionFile) return undefined;
  if (Object.values(messages.value).some(item => item.bindingId === link.bindingId && item.state === "running")) return undefined;
  return queuedOf(link.bindingId)[0];
}

const needsOwner = (link: HarnessLinkStatus) => isAcpFileKey(link.settings.sessionFile, "agy");

/** 等主人点「投递」的来信。 */
const ownerLetters = computed(() => Object.values(links.value).filter(needsOwner).flatMap(link => headOf(link) ?? []));

function pump() {
  schedule();
  const now = Date.now();
  tick.value = now;
  for (const link of Object.values(links.value)) {
    const head = needsOwner(link) ? undefined : headOf(link);
    if (head && now - (attempts.get(head.messageId) ?? 0) >= retryMs) void deliver(head);
  }
}

// 会话正忙、手机正在控制（409 且没有错误码）或已被别的窗口投走：接着等，不用主人处理。
function onlyWaiting(error: unknown) {
  const { status, code } = (error ?? {}) as Partial<HarnessRemoteRequestError>;
  return code === "ACP_TURN_RUNNING" || code === "LINK_MESSAGE_GONE" || (status === 409 && !code);
}

/** 投递一条来信；`confirmed` 表示主人亲自点的。投进去返回空串，否则返回原因。 */
async function deliver(item: HarnessLinkMessage, confirmed = false): Promise<string> {
  const { bindingId, messageId } = item;
  attempts.set(messageId, Date.now());
  try {
    await api.deliverLink(bindingId, { messageId, confirmed });
  } catch (error) {
    const reason = errorMessage(error, "来信没有投进联调会话");
    const since = holds.value[messageId]?.since ?? Date.now();
    setRecord(holds, messageId, onlyWaiting(error) ? undefined : { code: errorCode(error), reason, since });
    return reason;
  }
  setRecord(holds, messageId, undefined);
  const { sessionDirectory, sessionFile } = links.value[bindingId]?.settings ?? {};
  if (sessionDirectory && sessionFile) hooks.delivered?.(sessionDirectory, sessionFile);
  return "";
}

/** 事件流入口：处理联调事件，返回是否已消费。 */
function handleEvent(event: HarnessRemoteEvent) {
  if (event.type === "link.state") {
    setRecord(links, event.status.bindingId, event.status);
    if (!event.status.active) {
      for (const item of Object.values(messages.value)) if (item.bindingId === event.status.bindingId) setRecord(messages, item.messageId, undefined);
    }
  } else if (event.type === "link.audit") {
    audits.value = { ...audits.value, [event.bindingId]: [event.entry, ...(audits.value[event.bindingId] ?? [])].slice(0, auditMax) };
  } else if (event.type === "link.message") {
    const done = event.message.state === "done" || event.message.state === "failed";
    setRecord(messages, event.message.messageId, done ? undefined : event.message);
    if (event.message.state !== "queued") {
      attempts.delete(event.message.messageId);
      setRecord(holds, event.message.messageId, undefined);
    }
  } else return false;
  pump();
  return true;
}

/** 新事件流建立：补齐开启中的联调与来信（停止的联调只保留事件里收到的原因）。 */
async function load() {
  try {
    const overview = await api.linkOverview();
    const next: Record<string, HarnessLinkStatus> = {};
    for (const item of Object.values(links.value)) if (!item.active) next[item.bindingId] = item;
    for (const item of overview.links) next[item.bindingId] = item;
    links.value = next;
    messages.value = Object.fromEntries(overview.messages.filter(item => item.state === "queued" || item.state === "running").map(item => [item.messageId, item]));
  } catch {
    // 旧宿主没有联调路由：保持空
  }
  pump();
}

async function loadAudit(bindingId: string) {
  try {
    audits.value = { ...audits.value, [bindingId]: (await api.linkAudit(bindingId)).slice(0, auditMax) };
  } catch {
    // 保留事件流里已收到的记录
  }
}

/** 投不进去超过 `stuckMs` 的队首来信（按绑定）：状态条与联调面板据此提示主人处理。 */
const stuckBindings = computed(() => {
  const now = Math.max(tick.value, Date.now());
  const result = new Map<string, LinkHold>();
  for (const [messageId, hold] of Object.entries(holds.value)) {
    const item = messages.value[messageId];
    if (item?.state === "queued" && now - hold.since >= stuckMs) result.set(item.bindingId, hold);
  }
  return result;
});

export function useLinkStore() {
  return { links, messages, audits, dialogId, dialogTerminalId, panelId, openDialog, ownerLetters, deliver, stuckBindings, hooks, registerHooks, queuedOf, handleEvent, load, loadAudit, pump };
}
