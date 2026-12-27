import { computed, shallowRef, watch, type ComputedRef, type InjectionKey } from "vue";
import { kernelLabels } from "@coda/contracts/harnessKernels";
import type { HarnessRemoteEvent } from "@coda/contracts/harnessRemote";
import type { SessionLetter, SessionLetterStatus, SessionLinks, SessionPeer } from "@coda/contracts/harnessSessions";
import { parseAcpFileKey } from "../acp/acpSession";
import { parseTuiFileKey } from "../cc/ccSession";
import { tryUseHost } from "../host";
import { useLinkStore } from "../remote/link/linkStore";
import { fetchLinks } from "./sessionsApi";

// 会话之间的来往（设计 harnessSessionToolkitDesign §7）：只取页面上打开着的会话，远程事件流的 `sessions.changed` 提到它时重取。
// 分屏里可能同时开着几个 Harness 页面，所以按会话键存一份，各页面看自己那个。

const links = shallowRef<Record<string, SessionLinks>>({});
/** 打开着的会话 → 有几个页面在看。 */
const watched = new Map<string, number>();
const loading = new Map<string, Promise<void>>();
/** 正在取的时候又有变化：取完再取一次。 */
const outdated = new Set<string>();

export const sessionKernel = (key: string): SessionPeer["kernel"] | undefined => parseAcpFileKey(key)?.vendor ?? parseTuiFileKey(key)?.adapter;
export const peerTitle = (peer: SessionPeer) => peer.title || "未命名对话";
/** 内核与所在工程，远程会话写主机。 */
export const peerSource = (peer: SessionPeer) => `${kernelLabels[peer.kernel]} · ${peer.host ?? peer.project}`;
/** 对方在远端，或记录里已经查不到是谁。 */
export const isForeign = (peer: SessionPeer | undefined) => !peer || Boolean(peer.host);

export const letterWords: Record<SessionLetterStatus, string> = {
  waiting: "排队",
  needsOwner: "等你投递",
  paused: "已暂停",
  running: "处理中",
  done: "已处理",
  failed: "失败",
  cancelled: "已取消",
};
export const needsOwner = (status: SessionLetterStatus) => status === "needsOwner" || status === "paused";
/** 还没送到对方的消息，或还没到时候的提醒。 */
export const isPending = ({ status }: SessionLetter) => status === "waiting" || needsOwner(status);
/** 有来往，或有消息、提醒等着：输入框上方才出现胶囊。 */
export const hasLinks = (item: SessionLinks | undefined) => Boolean(item && (item.peers.length || item.letters.some(isPending)));

/** 刚变成要主人处理的消息，提醒一次；主人不一定开着这两个会话。 */
function announce({ id, status, from, to, excerpt, reason }: SessionLetter) {
  const paused = status === "paused";
  tryUseHost()?.notifyAttention?.({
    kind: "approval",
    title: paused ? "会话来往已暂停" : "有一条会话消息等你投递",
    body: paused && from ? `「${peerTitle(from)}」和「${peerTitle(to)}」${reason ?? ""}` : `发给「${peerTitle(to)}」：${excerpt}`,
    dedupeKey: `sessions:${id}:${status}`,
  });
}

async function fetchLatest(key: string) {
  try {
    do {
      outdated.delete(key);
      const found = await fetchLinks(key);
      links.value = { ...links.value, [key]: found };
    } while (outdated.has(key) && watched.has(key));
  } catch {
    // 读不到时留着上一次的，下次变化或重连再取
  } finally {
    loading.delete(key);
    outdated.delete(key);
  }
}

/** 取完最新的一份才算完，不会失败。 */
function load(key: string): Promise<void> {
  const current = loading.get(key);
  if (current) {
    outdated.add(key);
    return current;
  }
  const run = fetchLatest(key);
  loading.set(key, run);
  return run;
}

/** 事件流重新连上，中间的变化没收到：重取打开着的会话。 */
function reload() {
  for (const key of watched.keys()) void load(key);
}

/** 事件流入口，返回是否已消费。 */
function handleEvent(event: HarnessRemoteEvent): boolean {
  if (event.type !== "sessions.changed") return false;
  const { letter } = event;
  if (letter && needsOwner(letter.status)) announce(letter);
  // 收件会话可能还没在本页打开过：和联调来信一样连上它那家内核的事件流，才收得到授权提醒
  else if (letter) useLinkStore().hooks.delivered?.(letter.to.directory, letter.to.key, letter.returns);
  for (const key of event.keys) if (watched.has(key)) void load(key);
  return true;
}

export const sessionLinksStore = { handleEvent, reload };

/** 当前会话的来往，由 Harness 页面提供给会话里的行与输入框上方的胶囊。 */
export interface SessionLinksSlot {
  links: ComputedRef<SessionLinks | undefined>;
  /** 到那个会话去。 */
  open(peer: SessionPeer): void;
  refresh(): Promise<void>;
}
export const sessionLinksKey: InjectionKey<SessionLinksSlot> = Symbol("sessionLinks");

/** 按消息编号从已载入的会话记录里取对方回复的全文，没有时为空串。 */
export const sessionReplyKey: InjectionKey<(letterId: string) => string> = Symbol("sessionReply");

/** `current` 是页面上打开着的会话键；没在会话里、或是以前的 Coda 会话时不取。 */
export function useSessionLinks(current: () => string | undefined, open: SessionLinksSlot["open"]): SessionLinksSlot {
  const key = computed(() => {
    const file = current();
    return file && sessionKernel(file) ? file : "";
  });
  const refresh = async () => { if (key.value) await load(key.value); };
  watch(key, (value, _previous, onCleanup) => {
    if (!value) return;
    watched.set(value, (watched.get(value) ?? 0) + 1);
    void refresh();
    onCleanup(() => {
      const rest = (watched.get(value) ?? 1) - 1;
      if (rest) watched.set(value, rest);
      else watched.delete(value);
    });
  }, { immediate: true });
  return { links: computed(() => links.value[key.value]), open, refresh };
}
