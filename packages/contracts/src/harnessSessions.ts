// 会话互通与工作流（`/api/harness/sessions/*`，工具包 `coda-sessions`）前后端共用契约：本机外部内核会话与 VPS 终端会话之间的来往，以及由主会话安排的多步工作。
// 会话键与左栏相同：`acp:<codex|dsh|agy|claude>:<id>`、`tui:<claudeCode|codex|agy>:<id>`。设计见 docs/harnessSessionToolkitDesign.md。

export const harnessSessionsApiBase = "/api/harness/sessions";

/** 来往中的一方。 */
export type SessionPeer = {
  /** 会话键。 */
  key: string;
  kernel: "codex" | "dsh" | "agy" | "claude" | "claudeCode";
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
  /**
   * `wake` 是会话给自己定的提醒，没有 `from`。`task` 是工作流派给一步的任务，`report` 是交给主会话的进展（没有 `from`）：
   * 这两种只从事件里来，不进 `SessionLinks.letters`，状态只会是 `waiting` / `running`。
   */
  kind: "message" | "reply" | "wake" | "task" | "report";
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

/** `later` 计划里写明先不开始；`review` 做完等主会话审核；`interrupted` 没有做完（`reason` 写原因）。 */
export type SessionStepStatus = "later" | "queued" | "running" | "checking" | "review" | "passed" | "interrupted";

/** 工作流里的一步。 */
export type SessionStep = {
  id: string;
  title: string;
  status: SessionStepStatus;
  /** 排队或没有做完的原因，可直接显示。 */
  reason?: string;
  kernel: SessionPeer["kernel"];
  model?: string;
  /** 模型的来源，用量记在那里：内核自带、Coda 账号模型所在的分组，或自定义供应商的名字。 */
  source?: string;
  effort?: string;
  /** 执行它的会话。有没有开始看 `status`。 */
  peer?: SessionPeer;
  /** 由工作流新开的子会话；为假时借用已有会话。 */
  own: boolean;
  readOnly: boolean;
  /** 做完后由 Coda 应用程序运行的检查命令。 */
  check?: string;
  /** 最近一次检查的结果；`skipped` 是没有运行。 */
  checked?: "passed" | "failed" | "skipped";
  /** 主会话退回了几次，主人点「继续」后重新数。 */
  returned: number;
  /** 这一轮里检查没过几次。 */
  checks: number;
  /** 最近一次结论的开头。 */
  excerpt?: string;
  /** 改动过的文件数。 */
  files: number;
  tokens: number;
  startedAt?: number;
  endedAt?: number;
};

/** `reviewing` 等主会话决定下一步；`paused` 等主人点「继续」（`reason` 写原因）；`stopped` 没有全部做完就结束。 */
export type SessionFlowStatus = "running" | "reviewing" | "paused" | "done" | "stopped";

/** 一个工作流：主会话拟计划和审核，各步由子会话或借来的会话去做。 */
export type SessionFlow = {
  id: string;
  title: string;
  status: SessionFlowStatus;
  reason?: string;
  main: SessionPeer;
  round: number;
  /** 轮数上限；主人每点一次「继续」再加一份。 */
  limit: number;
  /** 主会话开着完全访问，没有确认计划就开始。 */
  full: boolean;
  steps: SessionStep[];
  /** 主会话收尾时写的总结。 */
  summary?: string;
  at: number;
  endedAt?: number;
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
  /** 这个会话正在主持或最近主持过的工作流；子会话给它所属的那个（`main` 是别的会话），借来当步骤的只在进行中给。 */
  flow?: SessionFlow;
};
