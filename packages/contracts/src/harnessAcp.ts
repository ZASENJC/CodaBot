// Coda Harness 外部内核（`/api/harness/acp/*`，按供应商接入：官方 `agy acp`、DeepSeek Harness `dsh`、Grok Build `grok agent stdio` 与本机 Codex `codex app-server`）前后端共用契约，
// 与 `crates/codaLocalKernel/src/acp/api.rs` 逐字段对应。
import type { ClientKernelCompatibility } from "./clientPolicy";
import type { TrajectoryLane } from "./agent/toolCalls";

export type { TrajectoryLane };

export const harnessAcpApiBase = "/api/harness/acp";

/** 外部内核供应商：每个供应商一个后端中枢、一条事件流；所有 `/api/harness/acp/*` 请求用查询参数 `vendor` 选中枢，缺省 `agy`。 */
export const builtinAcpVendors = ["agy", "dsh", "codex", "grok", "claude"] as const;
export type AcpVendor = typeof builtinAcpVendors[number];
export type GenericAcpVendor = `ext-${"local" | "acp"}-${string}`;
export type LocalAcpVendor = AcpVendor | GenericAcpVendor;

export function isGenericAcpVendor(id: unknown): id is GenericAcpVendor {
  return typeof id === "string" && /^ext-(?:local|acp)-[a-z][a-z0-9-]{0,47}$/.test(id);
}

export function isLocalAcpVendor(id: unknown): id is LocalAcpVendor {
  return builtinAcpVendors.some(vendor => vendor === id) || isGenericAcpVendor(id);
}

/** 中栏内核：内置 Coda、本机外部内核（`agy` / `dsh` / `codex` / `grok`，内核标识为 `acp:<供应商>`）、远程 Claude Code / Antigravity 原版 TUI（`tui:claudeCode` / `tui:agy`，设计 harnessTermViewDesign §6.1）。 */
export type HarnessKernelId = "codacli" | `acp:${LocalAcpVendor}` | "tui:claudeCode" | "tui:agy" | "tui:codex";

/** 供应商能力：中栏据此显示或隐藏部件（回放、回合中追加输入、模式菜单、计划、提问表单、分叉、额度、认证）。 */
export type AcpVendorFeatures = {
  /** `session/load` 回放历史（`agy` 有；`dsh` 无，改读会话日志）。 */
  replay: boolean;
  /** 回合进行中追加输入（Steering）。 */
  steering: boolean;
  /** 会话模式 / 权限预设菜单。 */
  modes: boolean;
  plan: boolean;
  /** 提问表单。 */
  elicit: boolean;
  fork: boolean;
  /** 账号额度。 */
  usage: boolean;
  /** 认证 / 退出登录。 */
  auth: boolean;
  /** 打开旧会话时由 Coda 读日志投影（`dsh`）。 */
  historyLog: boolean;
  /**
   * 会话互通：`autoStart` 收到其他会话的消息后不用主人点击就能开始一轮；`lower` 能让某一轮按更低的权限执行；
   * `toolBytes` 是能接受的工具说明总量（字节），缺省为不限制。
   */
  sessions: { autoStart: boolean; lower: boolean; toolBytes?: number };
  /** 支持的操作，斜杠菜单与「＋」菜单按它显示入口。 */
  actions: KernelActionName[];
};

/** 供应商版本校验（只有 `dsh` 有）：不在支持版本表内时后端拒绝启动，状态里照常带这一项。 */
export type AcpVersionCheck = {
  /** `dsh --version` 的结果。 */
  current: string;
  supported: boolean;
  /** 支持版本表，新在前。 */
  verified: string[];
};

/** 模型路由插件注册的一条路由（`dsh` 会话才有）。 */
export type AcpRouterRoute = {
  id: "coda" | "coda-custom";
  /** 插件注册这条路由成功。 */
  registered: boolean;
  /** 用户配置里已有同名路由。 */
  collision: boolean;
  /** 当前目录里这条路由的模型数。 */
  models: number;
  /** 模型数为 0 时的原因。 */
  reason?: "notLoggedIn" | "noProviders" | "unavailable";
};

/** 模型路由插件状态（`dsh` 会话才有）。 */
export type AcpRouterStatus = {
  /** `disabled`：宿主没有模型桥。 */
  state: "connected" | "pending" | "notLoaded" | "disabled";
  routes: AcpRouterRoute[];
};

export type AcpAuthState = "unknown" | "authenticated" | "authRequired";

export type AcpAuthMethod = {
  id: string;
  name: string;
  description?: string;
};

export type AcpConfigChoice = {
  value: string;
  name: string;
  description?: string;
  /** `dsh` 的模型选项按路由分组（后端把 ACP 的分组选项展平）：路由 id，如 `coda` / `coda-custom` / `deepseek-official` / 用户路由。 */
  group?: string;
  /** `dsh` 给出的分组显示名。 */
  groupName?: string;
};

export type AcpConfigOption = {
  id: string;
  name: string;
  category?: string;
  currentValue: string;
  options: AcpConfigChoice[];
};

export type AcpSlashCommand = {
  name: string;
  hint?: string;
  description?: string;
};

export type AcpTierInfo = {
  name: string;
  id?: string;
};

export type AcpPromptCapabilities = {
  image: boolean;
  audio?: boolean;
  audioModels?: string[];
  embeddedContext: boolean;
};

export type AcpAgentCapabilities = {
  grokCodaModels?: boolean;
  fork: boolean;
  additionalDirectories: boolean;
  logout: boolean;
  autoReview: boolean;
};

export type AcpPlanStatus = "pending" | "in_progress" | "done" | "skipped" | "failed";

export type AcpPlanEntry = {
  title: string;
  status: AcpPlanStatus | string;
  priority?: "high" | "medium" | "low" | string;
};

export type AcpContextUsage = {
  used: number;
  size: number;
  costAmount?: number;
  costCurrency?: string;
};

export type AcpLocation = {
  path: string;
  line?: number;
};

export type AcpMediaBlock = {
  kind: "image" | "audio" | string;
  mimeType: string;
  data: string;
};

export type AcpResourceLink = {
  uri: string;
  name: string;
  title?: string;
  mimeType?: string;
  description?: string;
};

export type AcpStatusResponse = {
  /** 本状态所属的供应商（同一供应商的事件流与状态一一对应）。 */
  vendor: LocalAcpVendor;
  vendorFeatures: AcpVendorFeatures;
  compatibility?: ClientKernelCompatibility;
  available: boolean;
  /** 供应商可执行文件的路径与版本（两种供应商都填；`agy` 同时保留 `agyPath` / `agyVersion`）。 */
  binaryPath?: string;
  binaryVersion?: string;
  /** 版本校验（`dsh` 才有）。 */
  versionCheck?: AcpVersionCheck;
  agyPath?: string;
  agyVersion?: string;
  agentName?: string;
  agentVersion?: string;
  launchArgs: string[];
  connected: boolean;
  authState: AcpAuthState;
  authMethods: AcpAuthMethod[];
  tier?: AcpTierInfo;
  error?: string;
  errorCode?: string;
  sandbox: boolean;
  /** 新建与载入的会话是否注入 Harness 远程工具包（`A-D11`，默认开启）。 */
  remoteToolkit: boolean;
  /** 新建与载入的会话是否注入 Coda for Work 协作空间工具包（workWorkspaceToolkitDesign §6，默认开启）。 */
  workspaceToolkit: boolean;
  /** 新建与载入的会话是否注入 Coda 受控浏览器工具包（`coda-browser`，默认自动按需使用）。 */
  browserToolkit?: boolean;
  /** 新建与载入的会话是否注入当前工程的记忆（`coda-memory`，默认开启）。 */
  memoryToolkit?: boolean;
  /** 新建与载入的会话是否注入会话互通工具包（`coda-sessions`，默认开启）。 */
  sessionToolkit?: boolean;
  /** 完全访问：agy 以 `--dangerously-skip-permissions` 运行（`A-D12`，默认关闭，主人确认后才开）；`dsh` 为权限预设 `danger-full-access`。 */
  fullAccess: boolean;
  /** `dsh` 记住的非完全访问权限预设；缺省沿用 `dsh` 的默认。 */
  preset?: string;
  /** 设置里手填的可执行文件路径（`agy` 为 `agyPath`，`dsh`、`grok`、Codex 为 `path`）。 */
  configuredPath: string;
  promptCapabilities: AcpPromptCapabilities;
  capabilities?: AcpAgentCapabilities;
};

export type AcpSettingsUpdateRequest = {
  agyPath?: string;
  /** 通用可执行文件路径（`dsh`、`grok`、Codex 用；`agy` 继续用 `agyPath`）。 */
  path?: string;
  /** `dsh` 记住的非完全访问权限预设；空字符串表示沿用 `dsh` 默认。 */
  preset?: string;
  sandbox?: boolean;
  remoteToolkit?: boolean;
  workspaceToolkit?: boolean;
  browserToolkit?: boolean;
  memoryToolkit?: boolean;
  sessionToolkit?: boolean;
  fullAccess?: boolean;
};

export type AcpAuthResponse = {
  ok: boolean;
  status: AcpStatusResponse;
  /** 浏览器 OAuth 登录链接（Codex ChatGPT 登录由前端经宿主打开）。 */
  authUrl?: string;
  /** 设备码登录一次性码（Codex Device Code）。 */
  userCode?: string;
  /** 设备码登录验证链接（Codex Device Code）。 */
  verificationUrl?: string;
};

export type AcpSessionSummary = {
  sessionId: string;
  cwd: string;
  title: string;
  updatedAt: string;
  running: boolean;
  /** 没有进行中的回合，但 agy 还有后台命令在跑或自己在接着输出。 */
  background: boolean;
};

export type AcpCreateSessionRequest = {
  directory: string;
  /** 仅 Grok Build 新会话可选，打开历史沿用原通道。 */
  codaModels?: boolean;
};

export type AcpListSessionsRequest = {
  directory: string;
  /** 可选返回条数上限（左栏首屏默认传 10，点击展开后再拉取更多）。 */
  limit?: number;
};

export type AcpListSessionsResponse = {
  sessions: AcpSessionSummary[];
  /** 当前目录下是否仍有更多未展开的可读（或待探测）会话。 */
  hasMore?: boolean;
};

export type AcpPermissionOption = {
  optionId: string;
  name: string;
  kind: string;
};

export type AcpDiffBlock = {
  path: string;
  oldText?: string;
  newText: string;
};

export type AcpToolCall = {
  toolCallId: string;
  name: string;
  title: string;
  kind: string;
  status: string;
  args: unknown;
  output?: string;
  /** 输出的原始总长（UTF-16 单位，即 JS 字符串长度），流式追加或省略过中间部分时才有；缺省即 `output` 的长度。 */
  outputLength?: number;
  diffs?: AcpDiffBlock[];
  locations?: string[];
  locationDetails?: AcpLocation[];
  media?: AcpMediaBlock[];
  resourceLinks?: AcpResourceLink[];
  terminalIds?: string[];
  /** 后端分类的语义轨道类别。 */
  lane?: TrajectoryLane;
  /** 后端记录的开始时间戳（Unix ms）。 */
  startedAt?: number;
  /** 后端记录的结束时间戳（Unix ms）。 */
  endedAt?: number;
};

export type AcpPermissionRequest = {
  requestId: string;
  sessionId: string;
  toolCallId: string;
  toolName: string;
  title: string;
  kind: string;
  args: unknown;
  diffs?: AcpDiffBlock[];
  options: AcpPermissionOption[];
  /** 本会话经注入的远程工具包读过远端不可信内容：卡片标出提示，「总是允许」类选项已去掉（`T-D10`）。 */
  tainted?: boolean;
  /** 内核给的理由（申请更宽的沙箱、放行网络等）。 */
  reason?: string;
  /** 提出请求的子代理名字；主会话自己提出时没有。 */
  agent?: string;
};

export type AcpElicitRequest = {
  requestId: string;
  sessionId: string;
  /** 提问所属的工具调用（`agy` 的 ask_question）。 */
  toolCallId?: string;
  message: string;
  /** ACP 表单提问的 `requestedSchema`：扁平对象，属性为字符串、数字、布尔、单选（`enum` / `oneOf`）与多选数组。 */
  schema?: unknown;
  /** 等主人决定的计划（消息里 `plan` 片段的编号）：答复内容为 `AcpPlanDecision`。 */
  planId?: string;
  /** 提问的子代理名字；主会话自己提问时没有。 */
  agent?: string;
};

export type AcpPlanDecision = { decision: "approve" | "revise"; feedback?: string };

export type AcpUsage = {
  inputTokens: number;
  outputTokens: number;
  cachedReadTokens: number;
  cachedWriteTokens: number;
  thoughtTokens: number;
  totalTokens: number;
};

/** 单个外部账号额度时间窗（与 `crates/codaLocalKernel/src/quota.rs` 逐字段对应）。 */
export type HarnessQuotaBucket = {
  id: string;
  name: string;
  /** `"5h"` | `"weekly"` | `"extra"` | `"other"` */
  window: "5h" | "weekly" | "extra" | "other" | string;
  /** 剩余比例 `0..1`（停用时缺省）。 */
  remainingFraction?: number;
  /** 已用百分比 `0..100`（停用时缺省）。 */
  usedPercent?: number;
  /** ISO 8601 重置时间（`agy usage --json` 提供）。 */
  resetTime?: string;
  /** 人类可读的重置时间说明（Claude Code `/usage` 面板提供）。 */
  resetText?: string;
  description?: string;
  disabled?: boolean;
};

/** 一组共享额度池的模型分组。 */
export type HarnessQuotaGroup = {
  name: string;
  description?: string;
  buckets: HarnessQuotaBucket[];
};

/** 外部账号额度快照（本地 `acp:agy` / `acp:codex`、远程 `tui:agy` 与远程 `tui:claudeCode` 共用，仅驻留内存不落盘）。 */
export type HarnessAccountQuota = {
  source: "acp:agy" | "acp:codex" | "tui:agy" | "tui:claudeCode" | string;
  tier?: string;
  authMethod?: string;
  description?: string;
  notice?: string;
  groups: HarnessQuotaGroup[];
  rawLines?: string[];
  fetchedAt: number;
  cached?: boolean;
};

export type AcpMessageAttachment = {
  kind: string;
  name: string;
  path?: string;
  mimeType?: string;
};

/**
 * `live` 只在前端出现：`dsh` 还没定稿的实时块（`<attempt>:<block>`，见 `acp.live.*`），总排在消息末尾；
 * 定稿一致时去掉标记原地转正，作废时整体移除。
 */
export type AcpMessagePart =
  | { type: "text"; text: string; live?: string }
  /** `startedAt` / `endedAt` 只在前端实时收流时记下（毫秒），用来显示思考用时；回放的历史没有。 */
  | { type: "thinking"; text: string; startedAt?: number; endedAt?: number; live?: string }
  | { type: "tool"; tool: AcpToolCall; live?: string }
  | { type: "media"; media: AcpMediaBlock; live?: never }
  | { type: "resourceLink"; link: AcpResourceLink; live?: never }
  /** 内核交出的计划（Markdown）；`id` 相同的后到者替换先到者。 */
  | { type: "plan"; id: string; text: string; live?: never }
  | (AcpNotice & { type: "notice"; live?: never });

/** 过程提示：压缩、审查、钩子、改用模型、自动审核、内核命令、内核自己接着做的缘由、警告与回合失败的原因；`id` 相同的后到者替换先到者。 */
export type AcpNotice = {
  id: string;
  kind: "compact" | "review" | "hook" | "model" | "guard" | "command" | "resume" | "warning" | "error";
  text: string;
  /** 展开后才看的内容。 */
  detail?: string;
  running?: boolean;
  failed?: boolean;
};

/** 内核自己开的子代理与后台任务：消息流里的子代理小块与输入框上方的任务条都从这里取。 */
export type AcpTask = {
  id: string;
  kind: "agent" | "job";
  /** 启动它的工具调用。 */
  toolCallId?: string;
  /** 由另一个子代理启动时，那个子代理的编号。 */
  parentId?: string;
  title: string;
  /** 子代理的名字或类型。 */
  name?: string;
  model?: string;
  /** `waiting`：停在授权或提问上。 */
  status: "running" | "waiting" | "completed" | "failed" | "stopped";
  /** 运行中的当前动作。 */
  activity?: string;
  startedAt?: number;
  endedAt?: number;
  /** 已调用的工具次数。 */
  toolUses?: number;
  tokens?: number;
  /** 子代理交回的结果，或失败原因。 */
  result?: string;
};

/** 模型请求失败后正在重试；`attempt` 为 0 表示已恢复。 */
export type AcpRetry = { attempt: number; max?: number; message?: string };

/** 会话目标：内核据此自己接着跑多个回合。 */
export type AcpGoal = {
  objective: string;
  status: "active" | "paused" | "blocked" | "complete" | "usageLimited" | "budgetLimited";
  tokenBudget?: number;
  tokensUsed?: number;
  timeUsedSeconds?: number;
  /** 已跑的回合数与上限（`dsh`）。 */
  rounds?: number;
  maxRounds?: number;
  /** 受阻原因。 */
  reason?: string;
};

export type AcpMessage = {
  id: string;
  role: "user" | "assistant";
  text: string;
  parts?: AcpMessagePart[];
  attachments?: AcpMessageAttachment[];
  createdAt: number;
};

export type AcpSessionDetail = {
  compatibility?: ClientKernelCompatibility;
  codaToolsFull?: boolean;
  sessionId: string;
  directory: string;
  title: string;
  running: boolean;
  /** 同 `AcpSessionSummary.background`。 */
  background: boolean;
  configOptions: AcpConfigOption[];
  commands: AcpSlashCommand[];
  tier?: AcpTierInfo;
  messages: AcpMessage[];
  pendingPermissions: AcpPermissionRequest[];
  pendingElicitations: AcpElicitRequest[];
  /** 最近一个回合的用量。 */
  usage?: AcpUsage;
  contextUsage?: AcpContextUsage;
  plan?: AcpPlanEntry[];
  focus?: string;
  stopReason?: string;
  /** 其他 Codex 进程占用写入权，当前仅回放历史。 */
  codexWriterBusy?: boolean;
  /** 由工作流代开的子会话能做什么，不是子会话时没有：不单独列进左栏，只读的不能改权限。 */
  step?: "readOnly" | "write";
  /** 模型路由插件状态（`dsh` 会话才有）。 */
  router?: AcpRouterStatus;
  /** 本会话经 `coda-browser` 工具包（含子代理调用）当前关联的受控浏览器会话 ID。 */
  browserSessionId?: string;
  /** 正在生成、还没定稿的实时内容（`dsh`）；接在最后一条助手消息之后显示。 */
  live?: AcpLiveTail;
  tasks?: AcpTask[];
  goal?: AcpGoal;
  retry?: AcpRetry;
};

/** 实时块：思考、正文，或正在生成参数的工具调用（`text` 是参数 JSON 的已到部分）。 */
export type AcpLiveKind = "thinking" | "text" | "tool";

export type AcpLiveBlock = {
  block: number;
  kind: AcpLiveKind;
  text: string;
  toolCallId?: string;
  toolName?: string;
};

/** 一次生成里还没定稿的块。 */
export type AcpLiveTail = {
  attempt: string;
  blocks: AcpLiveBlock[];
};

export type AcpPromptAttachment =
  | { type: "image"; data: string; mimeType: string; name?: string }
  | { type: "audio"; data: string; mimeType: string; name?: string }
  | { type: "file"; path: string };

export type AcpPromptResponse = {
  accepted: boolean;
  steered: boolean;
};

export type AcpSetConfigRequest = {
  configId: string;
  value: string;
  /** 主人确认本工程新建的 Codex 会话也沿用完全访问。旧客户端只确认当前会话。 */
  forNewSessions?: boolean;
};

export type AcpSetConfigResponse = {
  configOptions: AcpConfigOption[];
};

export type AcpStreamEvent =
  | { type: "acp.tools.access"; sessionId: string; full: boolean }
  | { type: "hello"; streamId: string }
  | { type: "acp.status"; status: AcpStatusResponse }
  | { type: "acp.session.compatibility"; sessionId: string; compatibility: ClientKernelCompatibility }
  | {
      type: "acp.session.updated";
      sessionId: string;
      title?: string;
      configOptions?: AcpConfigOption[];
      commands?: AcpSlashCommand[];
      running?: boolean;
      usage?: AcpUsage;
      contextUsage?: AcpContextUsage;
      plan?: AcpPlanEntry[];
      focus?: string;
      background?: boolean;
      router?: AcpRouterStatus;
      /** 受控浏览器会话 ID 变化（空串表示已关闭清空）。 */
      browserSessionId?: string;
    }
  | { type: "acp.goal"; sessionId: string; goal: AcpGoal | null }
  | { type: "acp.task"; sessionId: string; task: AcpTask }
  | { type: "acp.retry"; sessionId: string; retry: AcpRetry }
  | { type: "acp.turn.start"; sessionId: string; promptId?: string; userMessage?: AcpMessage }
  | { type: "acp.turn.text"; sessionId: string; delta: string }
  | { type: "acp.turn.thinking"; sessionId: string; delta: string }
  /** 新片段；带编号的片段已经有了就原地替换。 */
  | { type: "acp.turn.part"; sessionId: string; part: AcpMessagePart }
  | { type: "acp.turn.tool"; sessionId: string; tool: AcpToolCall }
  /** 工具输出增量：`offset` 是这段之前的输出总长，与已有总长对不上即漏收，重新载入会话；输出过长时改发省略过的完整 `acp.turn.tool`。 */
  | { type: "acp.turn.toolOutput"; sessionId: string; toolCallId: string; offset: number; delta: string }
  /** 实时块增量：同一 `attempt` + `block` 依次拼接，块还没有时新建。 */
  | {
      type: "acp.live.delta";
      sessionId: string;
      attempt: string;
      block: number;
      kind: AcpLiveKind;
      delta: string;
      toolCallId?: string;
      toolName?: string;
    }
  /** 实时块与定稿一致：原地转正。 */
  | { type: "acp.live.commit"; sessionId: string; attempt: string; block: number }
  /** 这次生成剩下的实时块作废：整体移除。 */
  | { type: "acp.live.drop"; sessionId: string; attempt: string }
  | { type: "acp.turn.done"; sessionId: string; stopReason: string; usage?: AcpUsage }
  | { type: "acp.turn.error"; sessionId: string; message: string; code?: string }
  | { type: "acp.permission.requested"; permission: AcpPermissionRequest }
  | { type: "acp.permission.resolved"; sessionId: string; requestId: string; optionId?: string; cancelled: boolean }
  | { type: "acp.elicit.requested"; elicit: AcpElicitRequest }
  | { type: "acp.elicit.resolved"; sessionId: string; requestId: string; action: string };

export type KernelReviewTarget =
  | { type: "uncommittedChanges" }
  | { type: "baseBranch"; branch: string }
  | { type: "commit"; sha: string }
  | { type: "custom"; instructions: string };

/** 内核操作（`POST /sessions/{id}/action`）：斜杠命令面板、菜单与列表按钮都发它。会话目录、连接与权限由宿主决定，不在参数里。 */
export type KernelAction =
  | { action: "review"; target: KernelReviewTarget }
  | { action: "compact" }
  /** 主人自己在工程里跑一条命令，输出进会话（Codex 的 `!命令`）。 */
  | { action: "shell"; command: string }
  /** 内核插件带来的斜杠命令（`dsh`），原样执行。 */
  | { action: "command"; line: string }
  | { action: "plan"; active: boolean }
  | { action: "goal" | "clearGoal" }
  | { action: "setGoal"; objective: string; budget?: number }
  | { action: "changeGoal"; status: "active" | "paused" | "complete" }
  | { action: "turns" }
  | { action: "revert"; before: string; latest: string }
  /** 从某个已完成的回合分出新会话，结果带 `sessionId`。 */
  | { action: "branch"; at: string }
  | { action: "rename"; name: string }
  | { action: "threads"; list: "history" | "archived"; query?: string; cursor?: string }
  | { action: "archive" }
  | { action: "restore" | "remove"; threadId: string }
  /** 子代理自己的会话记录，结果带 `messages`。 */
  | { action: "agentMessages"; id: string }
  | { action: "jobs"; cursor?: string }
  | { action: "jobOutput" | "stopJob"; id: string }
  | { action: "skills" | "plugins" | "hooks" }
  | { action: "setSkill"; id: string; enabled: boolean }
  | { action: "installPlugin" | "removePlugin"; id: string }
  | { action: "addMarketplace"; source: string }
  | { action: "removeMarketplace" | "updateMarketplace"; name: string }
  | { action: "setHook"; id: string; trusted?: boolean; enabled?: boolean }
  | { action: "mcp"; cursor?: string }
  | { action: "reloadMcp" }
  | { action: "mcpLogin"; name: string }
  /** 放行一条被自动审核拦下的操作：`id` 是那条 `guard` 提示的编号，放行后提示的 `failed` 随即取消。 */
  | { action: "overrule"; id: string };

export type KernelActionName = KernelAction["action"];

/** 列表行上的按钮；`confirm` 是执行前要主人确认的一句话。 */
export type KernelButton = { label: string; action: KernelAction; confirm?: string; danger?: boolean };

export type KernelItem = {
  id?: string;
  name: string;
  detail?: string;
  /** 最近更新时间（毫秒）。 */
  at?: number;
  /** 状态短语，如「未信任」「启动失败」「12 个工具」。 */
  badge?: string;
  tone?: "active" | "danger";
  /** 可以打开的会话（历史列表）：已在 Coda 里打开过时是它的会话编号。 */
  open?: string;
  buttons?: KernelButton[];
};

export type KernelActionResult = {
  items?: KernelItem[];
  nextCursor?: string | null;
  /** 执行结果的一句话，前端直接显示。 */
  note?: string;
  goal?: AcpGoal | null;
  /** 最近一个回合的编号；回退时原样带回，期间会话变了就拒绝。 */
  latest?: string;
  /** 旧格式线程：回退与新格式的行为不同，页面要提示。 */
  legacy?: boolean;
  /** 新分出的会话。 */
  sessionId?: string;
  messages?: AcpMessage[];
  output?: string;
  /** 要在浏览器里打开的登录页。 */
  authUrl?: string;
};
