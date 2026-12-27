// 会话互通（`/api/harness/sessions/*`，工具包 `coda-sessions`）前后端共用契约：本机外部内核会话与 VPS 终端会话之间的来往。
// 会话键与左栏相同：`acp:<codex|dsh|agy>:<id>`、`tui:<claudeCode|codex|agy>:<id>`。设计见 docs/harnessSessionToolkitDesign.md。

export const harnessSessionsApiBase = "/api/harness/sessions";

/** 来往中的一方。 */
export type SessionPeer = {
  /** 会话键。 */
  key: string;
  kernel: "codex" | "dsh" | "agy" | "claudeCode";
  title: string;
  /** 本机工程目录。 */
  directory: string;
  /** 工程名。 */
  project: string;
  /** VPS 会话的主机别名。 */
  host?: string;
};

/** `waiting` 排队（`reason` 写原因）；`needsOwner` 等主人点「投递」；`paused` 自动来往到上限，等主人点「继续」。 */
export type SessionLetterStatus = "waiting" | "needsOwner" | "paused" | "running" | "done" | "failed" | "cancelled";

/** 一条消息、回复或定时提醒。 */
export type SessionLetter = {
  id: string;
  /** `wake` 是会话给自己定的提醒，没有 `from`。 */
  kind: "message" | "reply" | "wake";
  from?: SessionPeer;
  to: SessionPeer;
  /** 开头约 200 字；全文在两边会话的记录里。 */
  excerpt: string;
  /** 全文，只在 `needsOwner` 时给：主人看过才决定投不投。 */
  text?: string;
  /** 毫秒。 */
  at: number;
  endedAt?: number;
  status: SessionLetterStatus;
  /** 可直接显示的中文短句。 */
  reason?: string;
  /** 发起方开着完全访问，没有询问就发出。 */
  full: boolean;
  /** `kind` 为 `reply` 时原消息的编号。 */
  about?: string;
  /** `kind` 为 `message` 时已拿到回复。 */
  replied: boolean;
  error?: string;
};

/** 一个会话的全部来往（`GET /links?key=`）；没有来往时 `letters` 与 `peers` 为空。 */
export type SessionLinks = {
  key: string;
  /** 连续自动来往的上限。 */
  limit: number;
  /** 与这个会话有关的，旧到新，最多 100 条。 */
  letters: SessionLetter[];
  /** 最近来往的在前；`allowed` 是「之后都允许」，`running` 是对方正在跑。 */
  peers: { peer: SessionPeer; allowed: boolean; running: boolean }[];
};
