/** 其他会话经 `coda-sessions` 送来的一条：来信、对方的回复、会话给自己定的提醒，或工作流派来的任务与交回主会话的进展。 */
export type SessionLetterHead = {
  kind: "message" | "reply" | "wake" | "task" | "report";
  /** 回复写的是原消息的编号，任务与进展写的是工作流的编号，来信与提醒是它自己的。 */
  id: string;
  /** 对方的标题与来源（如「Codex · 工程名」）；提醒与进展没有。 */
  title?: string;
  source?: string;
  /** 这一轮的回答有别的会话接着办：来信与任务交回给对方，进展由主会话决定下一步。做完不用提醒主人。 */
  replies: boolean;
};

/** 用户消息里由宿主拼进去的部分：气泡只显示原话，来历另外标出来。 */
export type UserText = {
  text: string;
  /** 换内核继续时附在末尾的旧对话（externalKernelDesign §4.1）的标题。 */
  continued?: string;
  /** 远端联调来信（harnessRemoteLinkDesign §9.2）的来源。 */
  letter?: string;
  /** 不是主人说的，是其他会话送来的（harnessSessionToolkitDesign §7）。 */
  session?: SessionLetterHead;
};

const historyOpen = "<conversation_history";
const historyClose = "</conversation_history>";
const letterHead = /^\[远端联调来信 · (.*?)\] 以下消息来自远端联调终端，[^\n]*\n\n/u;
// 与宿主写开头的地方（`routes/harnessSessions/post.rs`）对应。
const sessionHead = /^\[(会话来信|会话回复|会话提醒|工作流任务|工作流进展) #([0-9a-f]{12})(?: · 来自「([^\n]*?)」（([^\n）]*)）)?\] ([^\n]*)(?:\n\n|$)/u;
const sessionKinds: Record<string, SessionLetterHead["kind"]> = { 会话来信: "message", 会话回复: "reply", 会话提醒: "wake", 工作流任务: "task", 工作流进展: "report" };

export function splitUserText(raw: string): UserText {
  const letter = letterHead.exec(raw);
  if (letter) return { text: raw.slice(letter[0].length), letter: letter[1] };
  const sent = sessionHead.exec(raw);
  if (sent) {
    const [head, name, id, title, source, note] = sent;
    const kind = sessionKinds[name!]!;
    const replies = kind === "task" || kind === "report" || (kind === "message" && !note!.includes("不用回复"));
    return { text: raw.slice(head.length), session: { kind, id: id!, title, source, replies } };
  }
  const at = raw.trimEnd().endsWith(historyClose) ? raw.lastIndexOf(historyOpen) : -1;
  const source = at < 0 ? null : /^<conversation_history source="([^"]*)">/u.exec(raw.slice(at));
  return source ? { text: raw.slice(0, at).trimEnd(), continued: source[1] || "旧对话" } : { text: raw };
}
