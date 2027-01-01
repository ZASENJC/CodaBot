import { shallowReactive } from "vue";
import type { AcpPromptAttachment, LocalAcpVendor } from "@coda/contracts/harnessAcp";
import type { HarnessQuoteItem } from "../host";

export type AcpDraft = {
  text: string;
  attachments: { label: string; payload: AcpPromptAttachment }[];
  quotes?: HarnessQuoteItem[];
  /** 接着哪段以前的 Coda 会话聊：第一条消息发出时由后端附上整理过的旧对话。 */
  continueFrom?: { file: string; title: string };
};
export type AcpDraftTarget = { vendor: LocalAcpVendor; directory: string; sessionId: string; fresh: boolean; grokCoda?: boolean };

// ACP 输入框里没发出的草稿按供应商、工程、会话保存，Grok 的两种来源分开记。
// 切换会话时存下当前会话的、换上目标会话的；切换内核、离开 Harness 页面卸载输入框时也存下，回来取出填回。
// 还没发过消息的新对话按工程记一份（重新进入页面后草稿会话会换新 id）。只在本次运行内保留，不写盘。
const drafts = shallowReactive(new Map<string, AcpDraft>());

// 工程换文件夹后会话可能换了编号：按旧编号存取的都归到新编号名下。
const renamed = new Map<string, string>();

function keyOf(target: AcpDraftTarget) {
  if (!target.fresh) return `session\n${target.vendor}\n${renamed.get(`${target.vendor}\n${target.sessionId}`) ?? target.sessionId}`;
  return `new\n${target.vendor}\n${JSON.stringify(target.directory)}${target.grokCoda ? "\ncoda" : ""}`;
}

const hasContent = (draft: AcpDraft) => Boolean(draft.text.trim() || draft.attachments.length || draft.quotes?.length);

/** 会话换了编号：已经存下的草稿搬过去，输入框随后按旧编号存的也归新编号。 */
export function renameAcpDraft(vendor: LocalAcpVendor, from: string, to: string) {
  const key = `session\n${vendor}\n${from}`;
  const draft = drafts.get(key);
  drafts.delete(key);
  renamed.set(`${vendor}\n${from}`, to);
  if (draft) drafts.set(`session\n${vendor}\n${to}`, draft);
}

export function keepAcpDraft(target: AcpDraftTarget, draft: AcpDraft) {
  if (hasContent(draft) || draft.continueFrom) drafts.set(keyOf(target), draft);
  else drafts.delete(keyOf(target));
}

export function keepAcpDraftIfEmpty(target: AcpDraftTarget, draft: AcpDraft) {
  if (!hasContent(draft)) return;
  const key = keyOf(target);
  const existing = drafts.get(key);
  if (existing && hasContent(existing)) return;
  drafts.set(key, draft);
}

export function takeAcpDraft(target: AcpDraftTarget): AcpDraft | undefined {
  const key = keyOf(target);
  const draft = drafts.get(key);
  drafts.delete(key);
  return draft;
}

/** 工程移出列表时丢弃它没发出的新对话草稿。 */
export function forgetNewAcpDrafts(directory: string) {
  const encoded = JSON.stringify(directory);
  for (const key of drafts.keys()) {
    const [kind, , dir] = key.split("\n");
    if (kind === "new" && dir === encoded) drafts.delete(key);
  }
}

/** 该供应商留有草稿的会话 id，新对话的草稿记为空串。 */
export function acpDraftSessions(vendor: LocalAcpVendor): string[] {
  return [...drafts].filter(([, draft]) => hasContent(draft)).map(([key]) => key.split("\n")).filter(parts => parts[1] === vendor)
    .map(([kind, , id]) => kind === "session" ? id ?? "" : "");
}

// 会话 id 相同就是同一会话：从新对话转为正式（第一条消息的回显到达）、载入完成后目录换成后端给的写法都不算换会话，
// 输入框照旧，期间新打的字不被搬走。都还没有会话时按工程区分；供应商不同一定不是同一会话。
export function sameDraftSession(a: AcpDraftTarget, b: AcpDraftTarget) {
  if (a.vendor !== b.vendor) return false;
  return a.sessionId || b.sessionId ? a.sessionId === b.sessionId : a.directory === b.directory && Boolean(a.grokCoda) === Boolean(b.grokCoda);
}
