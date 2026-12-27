/** 用户消息里由宿主拼进去的部分：气泡只显示原话，来历另外标出来。 */
export type UserText = {
  text: string;
  /** 换内核继续时附在末尾的旧对话（externalKernelDesign §4.1）的标题。 */
  continued?: string;
  /** 远端联调来信（harnessRemoteLinkDesign §9.2）的来源。 */
  letter?: string;
};

const historyOpen = "<conversation_history";
const historyClose = "</conversation_history>";
const letterHead = /^\[远端联调来信 · (.*?)\] 以下消息来自远端联调终端，[^\n]*\n\n/u;

export function splitUserText(raw: string): UserText {
  const letter = letterHead.exec(raw);
  if (letter) return { text: raw.slice(letter[0].length), letter: letter[1] };
  const at = raw.trimEnd().endsWith(historyClose) ? raw.lastIndexOf(historyOpen) : -1;
  const source = at < 0 ? null : /^<conversation_history source="([^"]*)">/u.exec(raw.slice(at));
  return source ? { text: raw.slice(0, at).trimEnd(), continued: source[1] || "旧对话" } : { text: raw };
}
