// 外部内核会话（本机内核与远程终端）的工具调用与思考如何成行：图标、名称、目标摘要、Diff 统计，以及把连续的
// 工具调用收成执行时间线（与内置内核 Harness 视图同一套规则：连续两个及以上的工具调用合成一条可展开的时间线）。
import type { Component } from "vue";
import {
  IconArrowsExchange,
  IconAtom,
  IconBrowser,
  IconCompass,
  IconDeviceDesktop,
  IconPencil,
  IconFileText,
  IconListCheck,
  IconMessageQuestion,
  IconMessageReply,
  IconSearch,
  IconTerminal2,
  IconTool,
  IconTrash,
  IconWebhook,
  IconWorld,
} from "@tabler/icons-vue";
import type { AcpDiffBlock, AcpMediaBlock, AcpMessage, AcpMessagePart, AcpNotice, AcpPlanEntry, AcpResourceLink, AcpToolCall, TrajectoryLane } from "@coda/contracts/harnessAcp";
import { collapseDiff, diffLines, type DiffRow } from "../remote/sync/lineDiff";
import type { SubagentTask } from "./subagentSlot";
import { codaToolIcon, codaToolNames, nativeToolIcons, nativeToolNames } from "./toolNames";

/**
 * 过程提示；`letter` 只有 CC 会话记录才有：子代理的来信，`detail` 是它的 Markdown 正文。
 * `turn` 在回合中读到，排进步骤里；`wake` 叫醒了空闲的会话，自成分界。带警告的来信用 `warning`，警告与正文一直完整显示。
 */
export type RowNotice = AcpNotice & { letter?: "turn" | "wake" };
export type RowNoticePart = RowNotice & { type: "notice"; live?: never };

export type RowPart = Exclude<AcpMessagePart, { type: "notice" }> | RowNoticePart;

/** 消息列表的一项：ACP 消息，加上 CC 会话记录才有的来信、分界 / 提示 / 打断（`note`）、回合已结束、排队送达、图片数与斜杠命令标记。 */
export type RowMessage = Omit<AcpMessage, "parts"> & {
  parts?: RowPart[];
  note?: { kind: "divider" | "notice" | "interrupted"; text: string; level?: string };
  closed?: boolean;
  queued?: boolean;
  images?: number;
  command?: boolean;
};

/** 消息所在回合：进行中、被停止或出错；正常结束的为空。 */
export type TurnPhase = "live" | "stopped" | undefined;
/** 按用户消息 id 记下的回合变化：`steered` 是回合进行中追加的输入，不另起回合；`stopped` 是由它开始的回合被停止或出错。 */
export type TurnMarks = ReadonlyMap<string, "steered" | "stopped">;

/** 各条消息所在回合的状态，与 `messages` 一一对应；`busy` 时最后一个回合在进行中。 */
export function turnPhases(messages: readonly RowMessage[], busy: boolean, marks?: TurnMarks): TurnPhase[] {
  const phases = new Array<TurnPhase>(messages.length);
  let end = messages.length;
  for (let i = end - 1; i >= 0; i -= 1) {
    if (i > 0 && !asksAnew(messages[i]!, marks)) continue;
    phases.fill(busy && end === messages.length ? "live" : marks?.get(messages[i]!.id) === "stopped" ? "stopped" : undefined, i, end);
    end = i;
  }
  return phases;
}

/** 主人新提的一件事；工作中追加的输入不算。 */
function asksAnew({ id, role, queued }: RowMessage, marks?: TurnMarks): boolean {
  return role === "user" && !queued && marks?.get(id) !== "steered";
}

/** 各条助手消息说完之后，内核有没有在同一次提问里自己接着做（后台任务完成、子代理交回结果），与 `messages` 一一对应。 */
export function continuedTurns(messages: readonly RowMessage[], marks?: TurnMarks): boolean[] {
  const continued = new Array<boolean>(messages.length).fill(false);
  let later = false;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const msg = messages[i]!;
    if (asksAnew(msg, marks)) later = false;
    if (msg.role !== "assistant" || msg.note) continue;
    continued[i] = later;
    later = true;
  }
  return continued;
}

/** 正文的语气：`aside` 是边做边说，`answer` 是回答；为空的还在说，两种都有可能。 */
export type ProseTone = "aside" | "answer" | undefined;

/**
 * 一条助手消息里各段正文的语气，下标同 `parts`。说完就停下的是回答；说完又接着做的，短的只是交代进展，长的仍是正经汇报：
 * 回合停过一次的（等后台任务、等子代理）从 200 字算起，回合没停的从 600 字算起。
 */
function proseTones(parts: readonly RowPart[], live: boolean, continued: boolean): ProseTone[] {
  const tones: ProseTone[] = [];
  let said: number[] = [];
  let size = 0;
  const settle = (reportLength: number) => {
    for (const at of said) tones[at] = size < reportLength ? "aside" : "answer";
    said = [];
    size = 0;
  };
  parts.forEach((part, at) => {
    if (part.type === "text") {
      said.push(at);
      size += part.text.length;
    } else if (part.type === "tool" || (part.type === "thinking" && part.text.trim())) {
      settle(600);
    } else if (part.type === "notice" && part.kind === "resume") {
      settle(200);
    }
  });
  if (!live) settle(continued ? 200 : 0);
  return tones;
}

export type AcpToolState = "running" | "pending" | "completed" | "failed";

/** ACP 的 `ToolCallStatus`：`pending` / `in_progress` / `completed` / `failed`，其余按执行中看待。 */
export function toolState(status: string): AcpToolState {
  if (status === "completed" || status === "failed" || status === "pending") return status;
  return "running";
}

// ACP `ToolKind` 的中文名，工具没有独立名称（只有标题）时用它。
const kindLabels: Record<string, string> = {
  execute: "运行命令",
  edit: "编辑文件",
  read: "读取",
  search: "搜索",
  fetch: "获取网页",
  delete: "删除",
  move: "移动",
  think: "思考",
  switch_mode: "切换模式",
};

const kindIcons: Record<string, Component> = {
  execute: IconTerminal2,
  edit: IconPencil,
  read: IconFileText,
  search: IconSearch,
  fetch: IconWorld,
  delete: IconTrash,
  move: IconArrowsExchange,
  think: IconAtom,
};

export function isTerminalTool(tool: AcpToolCall): boolean {
  const name = tool.name.toLowerCase();
  return tool.kind === "execute" || name.includes("command") || name === "bash" || name === "shell";
}

const imageGenToolNames = new Set([
  "generateimage",
  "imagegeneration",
  "createimage",
  "texttoimage",
  "makeimage",
]);

function normalizedToolSuffix(name: string): string {
  const leaf = name.split(/__|[:/]/).pop() ?? name;
  return leaf.replace(/[^a-z0-9]/gi, "").toLowerCase();
}

export function isImageGenTool(tool: AcpToolCall): boolean {
  return imageGenToolNames.has(normalizedToolSuffix(tool.name));
}

export function isActiveImageGenTool(tool: AcpToolCall): boolean {
  return isImageGenTool(tool) && toolState(tool.status) === "running";
}

export function imageGenAspectRatio(tool: AcpToolCall): string | undefined {
  const ratio = readString(tool.args, ["ratio", "aspectRatio", "aspect_ratio", "size"]);
  return ratio || undefined;
}

export function imageGenStatus(tool: AcpToolCall): string {
  const prompt = oneLine(readString(tool.args, ["prompt", "Prompt", "description", "Description"]));
  if (!prompt) return "正在生成图片";
  const snippet = prompt.length > 28 ? `${prompt.slice(0, 28)}…` : prompt;
  return `正在生成图片 · ${snippet}`;
}

function canonicalToolLeaf(raw: string): string {
  const trimmed = raw.trim();
  const stripped = trimmed.replace(/^run\s+/i, "").trim();
  const afterDunder = stripped.includes("__") ? stripped.slice(stripped.lastIndexOf("__") + 2) : stripped;
  const parts = afterDunder.split(/[:/.]/);
  return parts[parts.length - 1] ?? afterDunder;
}

function toolLeaf(name: string): string {
  return canonicalToolLeaf(name);
}

export function parseToolArgsObject(args: unknown): Record<string, unknown> | null {
  if (args && typeof args === "object" && !Array.isArray(args)) {
    return args as Record<string, unknown>;
  }
  if (typeof args === "string") {
    try {
      const parsed: unknown = JSON.parse(args);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        return parsed as Record<string, unknown>;
      }
    } catch { /* 非 JSON 字符串参数忽略 */ }
  }
  return null;
}

export function isPlanTool(tool: AcpToolCall): boolean {
  for (const raw of [tool.name, tool.title]) {
    if (!raw) continue;
    const leaf = canonicalToolLeaf(raw);
    if (leaf === "update_steps" || leaf === "TodoWrite" || leaf === "todo_write" || leaf === "update_plan") {
      return true;
    }
  }
  return false;
}

const codaBrowserActions = new Map([
  ["task", "浏览器任务"],
  ["open", "打开"], ["navigate", "前往网页"], ["snapshot", "查看页面"], ["read", "读取页面"], ["click", "点击"], ["hover", "悬停"],
  ["type", "输入"], ["pressKey", "按键"], ["scroll", "滚动"], ["screenshot", "截图"], ["tabs", "标签页"], ["newTab", "新标签页"],
  ["selectTab", "切换标签页"], ["closeTab", "关闭标签页"], ["close", "关闭"],
]);

function unwrapMcpToolCall(tool: AcpToolCall): { serverName: string; toolName: string; args?: Record<string, unknown> } | null {
  const isMcpWrapper = [tool.name, tool.title].some(raw => raw && canonicalToolLeaf(raw).toLowerCase() === "call_mcp_tool");
  if (!isMcpWrapper) return null;
  const rec = parseToolArgsObject(tool.args);
  if (!rec) return { serverName: "", toolName: "" };
  const serverName = readString(rec, ["ServerName", "serverName", "server_name", "server"]);
  const toolName = readString(rec, ["ToolName", "toolName", "tool_name", "tool"]);
  const rawInner = rec.Arguments ?? rec.arguments ?? rec.args;
  const args = parseToolArgsObject(rawInner) ?? undefined;
  return { serverName, toolName, args };
}

export function unwrapBrowserToolArgs(tool: AcpToolCall): Record<string, unknown> | undefined {
  const mcp = unwrapMcpToolCall(tool);
  if (mcp) return mcp.args;
  return parseToolArgsObject(tool.args) ?? undefined;
}

const codaBrowserServerPattern = /^coda[-_]browser(?:_[0-9a-f]{8})?$/i;

function isCodaBrowserServerName(name: string): boolean {
  return codaBrowserServerPattern.test(name.trim());
}

// 只影响工具行。原生操作没有 Coda 浏览器的会话句柄，不能进入画面接管。
export function nativeSurface(tool: AcpToolCall): string {
  const mcp = mcpCallOf(tool);
  if (mcp?.serverName === "cua_repl") {
    if (tool.title.startsWith("浏览器 · ")) return "浏览器";
    if (tool.title.startsWith("电脑操作 · ")) return "电脑操作";
    return "浏览器与电脑";
  }
  if (mcp?.serverName === "claude-in-chrome") return "Chrome";
  return "";
}

export function isBrowserToolCall(tool: AcpToolCall): boolean {
  const mcp = unwrapMcpToolCall(tool);
  if (mcp) {
    if (isCodaBrowserServerName(mcp.serverName)) return true;
    const strippedTool = mcp.toolName.trim();
    if (strippedTool) {
      const leaf = canonicalToolLeaf(strippedTool).toLowerCase();
      if (leaf === "browser" || /(?:^|[_:/.-])browser$/i.test(strippedTool)) return true;
    }
    return false;
  }
  for (const raw of [tool.name, tool.title]) {
    if (!raw) continue;
    const stripped = raw.trim().replace(/^run\s+/i, "").trim();
    const leaf = canonicalToolLeaf(stripped).toLowerCase();
    if (leaf === "browser" || /(?:^|[_:/.-])browser$/i.test(stripped)) {
      return true;
    }
  }
  return false;
}

export function isCodaBrowserToolCall(tool: AcpToolCall): boolean {
  const mcp = mcpCallOf(tool);
  if (mcp) {
    const server = mcp.serverName.trim();
    const toolLeafName = canonicalToolLeaf(mcp.toolName).toLowerCase();
    if (isCodaBrowserServerName(server)) {
      return !toolLeafName || toolLeafName === "browser";
    }
    if (server) return false;
    if (toolLeafName !== "browser") return false;
    if (tool.output && tool.output.includes("browserSessionId")) return true;
    const id = parseToolArgsObject(mcp.args)?.browserSessionId;
    return typeof id === "string" && !!id.trim();
  }
  if (!isBrowserToolCall(tool)) return false;
  const names = `${tool.name} ${tool.title}`.toLowerCase();
  if (names.includes("coda-browser") || names.includes("coda_browser")) return true;
  if (tool.output && tool.output.includes("browserSessionId")) return true;
  const args = parseToolArgsObject(tool.args);
  if (typeof args?.browserSessionId === "string" && args.browserSessionId.trim()) return true;
  return false;
}

function normalizeStepStatus(raw: unknown): AcpPlanEntry["status"] {
  const value = typeof raw === "string" ? raw.trim().toLowerCase() : "";
  if (value === "done" || value === "completed" || value === "complete" || value === "finished" || value === "success") return "done";
  if (value === "in_progress" || value === "inprogress" || value === "in-progress" || value === "running" || value === "active") return "in_progress";
  if (value === "skipped" || value === "cancelled" || value === "canceled") return "skipped";
  if (value === "failed" || value === "error" || value === "blocked") return "failed";
  return "pending";
}

/** 提取 `update_steps` / `TodoWrite` 工具参数里的结构化步骤清单。 */
export function planEntriesFromTool(tool: AcpToolCall): AcpPlanEntry[] {
  if (!isPlanTool(tool)) return [];
  const rec = parseToolArgsObject(tool.args);
  if (!rec) return [];
  const rawList = rec.steps ?? rec.todos ?? rec.plan ?? rec.entries ?? rec.items;
  if (!Array.isArray(rawList)) return [];
  return rawList.flatMap(item => {
    if (!item || typeof item !== "object") return [];
    const entry = item as Record<string, unknown>;
    const title = readString(entry, ["title", "content", "step", "text"]);
    if (!title) return [];
    const priority = readString(entry, ["priority"]).toLowerCase();
    return [{
      title,
      status: normalizeStepStatus(entry.status),
      priority: priority === "high" || priority === "medium" || priority === "low" ? priority : undefined,
    }];
  });
}

/** 提取 `update_focus` 工具参数里的活动焦点短语。 */
export function focusFromTool(tool: AcpToolCall): string {
  const isFocus = [tool.name, tool.title].some(raw => raw && canonicalToolLeaf(raw) === "update_focus");
  if (!isFocus) return "";
  const rec = parseToolArgsObject(tool.args);
  return readString(rec, ["focus"]);
}

export type AcpSubagentInfo = {
  role: string;
  typeName?: string;
  model?: string;
  workspace?: string;
  prompt?: string;
};

const subagentToolNames = new Set(["invoke_subagent", "Task", "Agent", "subagent", "subagent_fork", "spawnAgent"]);

/** 提取委派子代理的调用信息；`inherit`（沿用主会话）等于没有另外指定。 */
export function subagentInfoFromTool(tool: AcpToolCall): AcpSubagentInfo | null {
  if (!subagentToolNames.has(toolLeaf(tool.name))) return null;
  const own = (keys: readonly string[]) => {
    const value = readString(tool.args, keys).trim();
    return value && value !== "inherit" ? value : undefined;
  };
  const prompt = own(["Prompt", "prompt"]);
  const typeName = own(["TypeName", "subagent_type", "type"]);
  const role = own(["Role", "role", "description", "name"]) ?? typeName ?? (prompt && firstLine(prompt).replace(/[。.；;，,]$/, ""));
  if (!role) return null;
  return { role: oneLine(role), typeName: typeName === role ? undefined : typeName, model: own(["Model", "model"]), workspace: own(["Workspace", "workspace"]), prompt };
}

// 启动后台子代理时工具只回执一句编号说明，不是它的结果。
const launchReceipt = /^(?:Async agent launched|Created the following subagent|Started subagent)/i;

/** 工具输出里可当作子代理结果的正文；只有启动回执时为空。 */
export function subagentOutput(tool: AcpToolCall): string {
  const output = tool.output?.trim() ?? "";
  return launchReceipt.test(output) ? "" : output;
}

/** 子代理或后台任务可显示的结果：失败而没有正文时用完成通知里的说明（失败原因）。 */
export function taskResult(task: SubagentTask): string | undefined {
  return task.result || (task.kind === "background" || task.status === "failed" ? task.summary : undefined);
}

/** 去掉强调记号；反引号里的原样保留，下划线多半是文件名的一部分，不动。 */
function plainInline(text: string): string {
  return text.split("`").map((piece, index) => (index % 2 ? piece : piece.replace(/\*+|~~/g, ""))).join("");
}

/** 去掉 Markdown 标记后的首个非空行，用作一行摘要。 */
export function firstLine(raw: string): string {
  const line = raw.split(/\r?\n/).map(part => plainInline(part.replace(/^\s*(?:#{1,6}|[-*+>]|\d+[.)])\s+/, "")).trim()).find(Boolean) ?? "";
  return line.length > 120 ? `${line.slice(0, 120)}…` : line;
}

export function toolIcon(tool: AcpToolCall): Component {
  if (questionItems(tool).length) return IconMessageQuestion;
  if (isPlanTool(tool)) return IconListCheck;
  const surface = nativeSurface(tool);
  if (surface === "电脑操作" || surface === "浏览器与电脑") return IconDeviceDesktop;
  if (surface || isBrowserToolCall(tool)) return IconBrowser;
  const mcp = mcpCallOf(tool);
  if (mcp) return codaToolIcon(mcp.toolName) ?? IconTool;
  const leaf = toolLeaf(tool.name);
  if (leaf === "update_focus") return IconCompass;
  if (nativeToolIcons[leaf]) return nativeToolIcons[leaf]!;
  if (codaToolNames[leaf]) return codaToolIcon(leaf) ?? IconTool;
  if (isTerminalTool(tool)) return IconTerminal2;
  if (tool.diffs?.length) return IconPencil;
  return kindIcons[tool.kind] ?? IconTool;
}

/** MCP 工具的服务器、工具名与参数：`mcp__服务器__工具`，或 `agy` 用 `call_mcp_tool` 转述的；不是 MCP 工具时为空。 */
function mcpCallOf(tool: AcpToolCall): { serverName: string; toolName: string; args: unknown } | null {
  const wrapped = unwrapMcpToolCall(tool);
  if (wrapped) return { ...wrapped, args: wrapped.args };
  if (!/^mcp_/.test(tool.name)) return null;
  const [, serverName = "", toolName = toolLeaf(tool.name)] = /^mcp__(.+?)__(.+)$/.exec(tool.name) ?? [];
  return { serverName, toolName, args: tool.args };
}

const codaSessionsServerPattern = /^coda[-_]sessions(?:_[0-9a-f]{8})?$/i;

/** Coda 会话工具包（`coda-sessions`）的调用：工具名与参数；不是时为空。 */
export function sessionCallOf(tool: AcpToolCall): { name: string; args: Record<string, unknown> } | null {
  const mcp = mcpCallOf(tool);
  if (!mcp || !codaSessionsServerPattern.test(mcp.serverName.trim())) return null;
  return { name: mcp.toolName, args: parseToolArgsObject(mcp.args) ?? {} };
}

const resultIds = { letterId: /letterId\\*"\s*:\s*\\*"([0-9a-f]{12})/, flowId: /flowId\\*"\s*:\s*\\*"([0-9a-f]{12})/ };

/** 会话工具的结果对象（消息按 `letterId` 认，工作流按 `flowId`）：有的内核原样给出 JSON，有的外面再包一层 `content` 或加几行说明；解析不了时只取编号。 */
export function sessionResultOf(tool: AcpToolCall, by: keyof typeof resultIds = "letterId"): Record<string, unknown> | null {
  const read = (raw: unknown, depth: number): Record<string, unknown> | null => {
    if (depth > 6 || !raw) return null;
    if (typeof raw === "string") {
      const id = resultIds[by].exec(raw)?.[1];
      if (!id) return null;
      return read(parseToolArgsObject(raw.slice(raw.indexOf("{"), raw.lastIndexOf("}") + 1)), depth + 1) ?? { [by]: id };
    }
    if (typeof raw !== "object") return null;
    const record = raw as Record<string, unknown>;
    if (typeof record[by] === "string") return record;
    for (const value of Object.values(record)) {
      const found = read(value, depth + 1);
      if (found) return found;
    }
    return null;
  };
  return read(tool.output, 0);
}

/** 主会话对工作流的一次安排。 */
export type FlowCall = {
  /** 工具调用的编号。 */
  id: string;
  /** `workflowStart` 交计划，`workflowNext` 退回、开始、加步骤或结束。 */
  starts: boolean;
  args: Record<string, unknown>;
  /** 结果里的工作流编号，与那时各步的情况；还没有结果时为空。 */
  result: Record<string, unknown> | null;
  output?: string;
};

/** 工作流的一次安排；只是查进度、或参数还没到齐时为空。 */
export function flowCallOf(tool: AcpToolCall): FlowCall | null {
  const call = sessionCallOf(tool);
  if (call?.name !== "workflowStart" && call?.name !== "workflowNext") return null;
  const { steps, send, add, finish } = call.args;
  const starts = call.name === "workflowStart";
  const given = starts ? [steps] : [send, add, finish];
  if (!given.some(value => (Array.isArray(value) ? value.length : typeof value === "string"))) return null;
  return { id: tool.toolCallId, starts, args: call.args, result: sessionResultOf(tool, "flowId"), output: tool.output };
}

/** 行首名称：各内核的原生工具与 Coda 的工具包用中文名，第三方工具用它自己的名字，都没有就用工具类型的中文名。 */
export function toolLabel(tool: AcpToolCall): string {
  if (questionItems(tool).length) return "提问";
  const surface = nativeSurface(tool);
  if (surface) return surface;
  if (isBrowserToolCall(tool)) return "浏览器";
  const mcp = mcpCallOf(tool);
  if (mcp) return codaToolNames[mcp.toolName] ?? (mcp.toolName || "MCP 工具");
  const leaf = toolLeaf(tool.name);
  const known = nativeToolNames[leaf] ?? codaToolNames[leaf];
  if (known) return known;
  if (tool.name && tool.name !== tool.title) return tool.name;
  return kindLabels[tool.kind] ?? "工具调用";
}

function oneLine(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

function readString(value: unknown, keys: readonly string[]): string {
  if (!value || typeof value !== "object") return "";
  const record = value as Record<string, unknown>;
  for (const key of keys) {
    const found = record[key];
    if (typeof found === "string" && found.trim()) return found;
  }
  return "";
}

export type AcpQuestionItem = { question: string; options: string[]; multi: boolean };

/** 提问类调用参数里的问题：`questions: [{ question, options, is_multi_select }]`，选项是文字或带 `label` 的对象；不是提问时为空。 */
export function questionItems(tool: AcpToolCall): AcpQuestionItem[] {
  const list = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>).questions : undefined;
  if (!Array.isArray(list)) return [];
  return list.flatMap(item => {
    const question = readString(item, ["question"]);
    if (!question) return [];
    const { options, is_multi_select: multiple, multiSelect } = item as Record<string, unknown>;
    return [{
      question,
      options: Array.isArray(options) ? options.map(option => (typeof option === "string" ? option.trim() : readString(option, ["label"]))).filter(Boolean) : [],
      multi: multiple === true || multiSelect === true,
    }];
  });
}

export function terminalCommand(tool: AcpToolCall): string {
  return readString(tool.args, ["command", "CommandLine", "commandLine", "cmd", "script"]);
}

export function shortPath(path: string, directory?: string): string {
  if (!path) return "";
  if (directory && path.startsWith(directory)) {
    const rest = path.slice(directory.length);
    if (/[/\\]$/.test(directory) || /^[/\\]/.test(rest)) return rest.replace(/^[/\\]+/, "") || path;
  }
  return path;
}

/** 行内的目标：路径、命令、检索式用等宽字体（`mono`）；说明文字用正文字体，背后的整条命令放进 `hint` 供悬停查看；目标是文件时 `path` 是没有缩短的路径（可带行号）。 */
export type ToolTarget = { text: string; mono: boolean; hint?: string; path?: string };

const prose = (text: string, hint?: string): ToolTarget => ({ text: oneLine(text), mono: false, hint: hint || undefined });
const code = (text: string): ToolTarget => ({ text: oneLine(text), mono: true });
const file = (path: string, lines: string, directory?: string): ToolTarget => ({ ...code(`${shortPath(path, directory)}${lines}`), path: `${path}${lines}` });

/** 只读了文件的一段时附上行号：`agy` 给起止行，Claude Code 与 dsh 给起始行加行数，其余看位置信息。 */
function lineRange(tool: AcpToolCall): string {
  const args = (tool.args && typeof tool.args === "object" ? tool.args : {}) as Record<string, unknown>;
  const start = args.StartLine ?? args.offset ?? tool.locationDetails?.[0]?.line;
  if (typeof start !== "number" || start < 1) return "";
  const end = args.EndLine ?? (typeof args.offset === "number" && typeof args.limit === "number" ? args.offset + args.limit - 1 : undefined);
  return typeof end === "number" && end > start ? `:${start}-${end}` : `:${start}`;
}

/** 按编号取子代理或后台任务的名字。 */
export type TaskNameOf = (id: string) => string | undefined;

const agentToolPattern = /^(?:wait|(?:wait|resume|close|interrupt)_?agent|send_?(?:input|message)|followup_?task)$/i;

/** 管理子代理的调用指向谁、说了什么：`codex` 给编号，`dsh` 直接给名字。 */
function agentTarget(tool: AcpToolCall, taskName?: TaskNameOf): string {
  const args = parseToolArgsObject(tool.args);
  const names = (Array.isArray(args?.agents) ? args.agents : []).flatMap(id => (typeof id === "string" ? taskName?.(id) ?? [] : []));
  const who = names.join("、") || readString(args, ["agent", "name"]);
  return [who, firstLine(readString(args, ["message", "prompt"]))].filter(Boolean).join("：");
}

/** MCP 工具的目标：参数里最说明问题的一项，都没有时第三方工具写它的服务器。 */
function mcpTarget({ serverName, toolName, args }: NonNullable<ReturnType<typeof mcpCallOf>>, directory?: string): ToolTarget {
  const exact = readString(args, ["command", "path", "remotePath", "file_path", "filePath", "url", "pattern"]);
  if (exact) return code(shortPath(exact, directory));
  return prose(readString(args, ["query", "title", "name", "objective", "text"]) || (codaToolNames[toolName] ? "" : serverName));
}

export function toolTargetInfo(tool: AcpToolCall, directory?: string, taskName?: TaskNameOf): ToolTarget {
  const leaf = toolLeaf(tool.name);
  const questions = questionItems(tool);
  if (questions.length) return prose(questions[0]!.question + (questions.length > 1 ? ` 等 ${questions.length} 个问题` : ""));
  const planSteps = planEntriesFromTool(tool);
  if (planSteps.length) {
    const done = planSteps.filter(step => step.status === "done").length;
    const active = planSteps.find(step => step.status === "in_progress");
    return prose(active ? `${done}/${planSteps.length} · ${active.title}` : `${done}/${planSteps.length}`);
  }
  if (leaf === "update_focus") {
    const focus = readString(tool.args, ["focus"]);
    if (focus) return prose(focus);
  }
  const sub = subagentInfoFromTool(tool);
  if (sub) return prose(sub.typeName ? `${sub.role} (${sub.typeName})` : sub.role);
  if (isBrowserToolCall(tool)) {
    const inner = unwrapBrowserToolArgs(tool);
    const url = readString(inner, ["url", "Url"]);
    if (url) return code(url);
    const action = readString(inner, ["action", "Action"]);
    if (action) return codaBrowserActions.has(action) ? prose(codaBrowserActions.get(action)!) : code(action);
  }
  const mcp = mcpCallOf(tool);
  if (mcp && nativeSurface(tool)) {
    const title = readString(mcp.args, ["title"]);
    return prose(title || mcp.toolName.replaceAll("_", " "));
  }
  if (mcp) return mcpTarget(mcp, directory);
  if (agentToolPattern.test(leaf)) {
    const target = agentTarget(tool, taskName);
    if (target) return prose(target);
  }
  const command = isTerminalTool(tool) ? oneLine(terminalCommand(tool)) : "";
  if (leaf === "run_command") {
    const summary = readString(tool.args, ["toolSummary"]);
    if (summary) return prose(summary, command);
  }
  const paths = tool.locations?.length ? tool.locations : tool.diffs?.map(diff => diff.path) ?? [];
  const path = paths[0] ?? readString(tool.args, ["path", "Path", "file_path", "filePath", "AbsolutePath", "TargetFile"]);
  // 读写单个文件时直接写路径：标题多半是「Read x」一类的英文说明。
  if (path && paths.length <= 1 && (tool.diffs?.length || /^(?:read|edit|delete|move)$/.test(tool.kind) || /^read(?:_file)?$/i.test(leaf))) {
    return file(path, lineRange(tool), directory);
  }
  // 搜索类先看检索式（目录是次要信息），后台任务看任务编号。
  if (/^(?:grep|glob)$/i.test(leaf)) {
    const pattern = readString(tool.args, ["pattern"]) || readString(tool.args, ["path"]);
    if (pattern) return code(pattern);
  }
  if (leaf === "job_output" || leaf === "job_kill") {
    const jobId = readString(tool.args, ["job_id"]);
    if (jobId) return code(taskName?.(jobId) ?? jobId);
  }
  if (leaf === "schedule") {
    const cron = readString(tool.args, ["CronExpression"]);
    if (cron) return code(cron);
    const secs = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>).DurationSeconds : undefined;
    if (typeof secs === "number") return prose(`${secs}s 定时器`);
  }
  if (leaf === "run_workflow") {
    const desc = readString(tool.args, ["Description"]);
    if (desc) return prose(desc);
  }
  if (leaf === "search_marketplace" && tool.args && typeof tool.args === "object") {
    const queries = (tool.args as Record<string, unknown>).queries;
    if (Array.isArray(queries)) {
      const first = queries.filter((q): q is string => typeof q === "string" && Boolean(q.trim())).join(", ");
      if (first) return prose(first);
    }
  }
  if (tool.title && tool.title !== tool.name && tool.title !== `Run ${tool.name}`) {
    const title = oneLine(tool.title);
    if (isTerminalTool(tool)) return !command || command.startsWith(title.replace(/(?:…|\.{3})$/, "")) ? code(title) : prose(title, command);
    // 标题本身是路径或网址时按等宽显示，其余当说明文字。
    return /\s/.test(title) || !/[\\/.]/.test(title) ? prose(title) : code(shortPath(title, directory));
  }
  if (command) return code(command);
  if (path) return file(path, lineRange(tool), directory);
  const query = readString(tool.args, ["query", "Query"]);
  return query ? prose(query) : code(readString(tool.args, ["pattern", "url", "Url", "Action", "action", "skill"]));
}

export function hasArgs(args: unknown): boolean {
  if (!args || typeof args !== "object") return false;
  return Object.keys(args as Record<string, unknown>).length > 0;
}

export function formatJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

export type AcpDiffView = { path: string; rows: DiffRow[]; added: number; removed: number };

const diffCache = new WeakMap<AcpDiffBlock, AcpDiffView>();
const diffLruMax = 256;
const diffLru = new Map<string, { oldText: string; newText: string; view: AcpDiffView }>();

function hashText(text: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i += 1) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

/** 按行对比旧文与新文，只留改动附近的上下文；按对象与内容双层缓存，避免重建消息数组时重复做行级 diff。 */
export function diffView(diff: AcpDiffBlock): AcpDiffView {
  const cached = diffCache.get(diff);
  if (cached) return cached;
  const oldText = diff.oldText ?? "";
  const newText = diff.newText;
  const key = `${diff.path}\0${oldText.length}\0${newText.length}\0${hashText(oldText)}\0${hashText(newText)}`;
  const hit = diffLru.get(key);
  if (hit && hit.oldText === oldText && hit.newText === newText) {
    diffLru.delete(key);
    diffLru.set(key, hit);
    diffCache.set(diff, hit.view);
    return hit.view;
  }
  const lines = diffLines(oldText, newText);
  let added = 0;
  let removed = 0;
  for (const line of lines) {
    if (line.kind === "add") added += 1;
    else if (line.kind === "del") removed += 1;
  }
  const view = { path: diff.path, rows: collapseDiff(lines), added, removed };
  diffCache.set(diff, view);
  if (diffLru.has(key)) diffLru.delete(key);
  diffLru.set(key, { oldText, newText, view });
  if (diffLru.size > diffLruMax) {
    const oldest = diffLru.keys().next().value;
    if (oldest !== undefined) diffLru.delete(oldest);
  }
  return view;
}

export function diffTotals(tools: readonly AcpToolCall[]): { added: number; removed: number } | undefined {
  let added = 0;
  let removed = 0;
  let any = false;
  for (const tool of tools) {
    for (const diff of tool.diffs ?? []) {
      const view = diffView(diff);
      added += view.added;
      removed += view.removed;
      any = true;
    }
  }
  return any ? { added, removed } : undefined;
}

export function formatSeconds(ms: number): string {
  if (ms < 9950) return `${(ms / 1000).toFixed(1)} 秒`;
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds} 秒`;
  const rest = seconds % 60;
  return rest ? `${Math.floor(seconds / 60)} 分 ${rest} 秒` : `${seconds / 60} 分`;
}

/** token 数的简写：不到一千照写，其余以 k 为单位。 */
export function formatTokens(count: number): string {
  return count >= 1000 ? `${(count / 1000).toFixed(count >= 100_000 ? 0 : 1)}k` : String(count);
}

/** 终端里读到的用时（`48s`、`1m 12s`）换成同一种写法，认不出时原样返回。 */
export function localElapsed(raw?: string): string | undefined {
  const match = /^(?:(\d+)h\s*)?(?:(\d+)m\s*)?(?:(\d+)s)?$/.exec(raw?.trim() ?? "");
  const seconds = match ? Number(match[1] ?? 0) * 3600 + Number(match[2] ?? 0) * 60 + Number(match[3] ?? 0) : 0;
  if (!seconds) return raw || undefined;
  return seconds < 60 ? `${seconds} 秒` : formatSeconds(seconds * 1000);
}

export function extractThinkingSnippet(raw: string): { lineIndex: number; text: string } | null {
  if (!raw) return null;
  const lines = raw
    .split(/\r?\n/)
    .map(line =>
      plainInline(line.trim().replace(/^#{1,6}\s+/, "").replace(/^[-*+]\s+/, "").replace(/^\d+[.)]\s+/, ""))
        .replace(/\s+/g, " ")
        .trim(),
    )
    .filter(Boolean);
  if (!lines.length) return null;
  let pickedIndex = lines.length - 1;
  if (lines[pickedIndex]!.length < 4 && lines.length >= 2) {
    pickedIndex = lines.length - 2;
  }
  const picked = lines[pickedIndex]!;
  const text = picked.length > 72 ? `${picked.slice(0, 72)}…` : picked;
  return { lineIndex: pickedIndex, text };
}

export function formatHarnessMessageTime(value?: string | number, nowMs = Date.now()): { short: string; full: string; iso: string } | null {
  if (value === undefined || value === null || value === "") return null;
  const ms = typeof value === "number" ? value : Date.parse(value);
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const date = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  const full = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
  // 与左侧栏 formatShortTime 一致的紧凑相对时间（now / 5m / 2h / 3d / 2w / 3mo / 1y）。
  const diffSec = Math.max(0, Math.floor((nowMs - ms) / 1000));
  let short: string;
  if (diffSec < 60) {
    short = "now";
  } else {
    const diffMin = Math.floor(diffSec / 60);
    if (diffMin < 60) {
      short = `${diffMin}m`;
    } else {
      const diffHour = Math.floor(diffMin / 60);
      if (diffHour < 24) {
        short = `${diffHour}h`;
      } else {
        const diffDay = Math.floor(diffHour / 24);
        if (diffDay < 7) short = `${diffDay}d`;
        else if (diffDay < 30) short = `${Math.floor(diffDay / 7)}w`;
        else if (diffDay < 365) short = `${Math.floor(diffDay / 30)}mo`;
        else short = `${Math.floor(diffDay / 365)}y`;
      }
    }
  }
  return { short, full, iso: date.toISOString() };
}

export type AcpTrajectoryAgent = {
  name: string;
  type?: string;
  /** 所用内核的标志、模型名与来源，工作流的步骤才有：各步可能不在同一个内核上。 */
  icon?: Component;
  model?: string;
  status: "running" | "waiting" | "done" | "error" | "stopped";
  activity?: string;
  /** 结果首行；完整正文在 `output`。 */
  result?: string;
  output?: string;
  steps?: number;
  /** 已用 token 的文字（如 `12.4k`）。 */
  tokens?: string;
  elapsed?: string;
};

export type AcpTrajectoryStep = {
  key: string;
  lane: TrajectoryLane;
  kind: "thinking" | "tool";
  status: "running" | "pending" | "done" | "error" | "interrupted";
  label: string;
  target?: string;
  targetMono?: boolean;
  /** 读写的文件（没有缩短的路径，可带行号）：供链接层直接打开。 */
  path?: string;
  hint?: string;
  icon?: Component;
  agent?: AcpTrajectoryAgent;
  diff?: { added: number; removed: number };
  duration?: string;
  durationMs?: number;
  startedAt?: number;
  endedAt?: number;
  /** 没有更多内容可看时为假。 */
  expandable?: boolean;
};

export type AcpTrajectorySummary = {
  status: "running" | "error" | "done";
  tickerKey: string;
  headline: string;
  detail?: string;
  detailMono?: boolean;
  stepCountLabel?: string;
  toolCount: number;
  duration?: string;
  diff?: { added: number; removed: number };
};

const validTrajectoryLanes = new Set<string>(["thinking", "explore", "search", "edit", "execute", "delegate"]);

export function resolveAcpToolLane(tool: AcpToolCall): TrajectoryLane {
  if (typeof tool.lane === "string" && validTrajectoryLanes.has(tool.lane)) {
    return tool.lane as TrajectoryLane;
  }
  const leaf = toolLeaf(tool.name).toLowerCase();
  if (
    leaf === "invoke_subagent" || leaf === "define_subagent" || leaf === "manage_subagents"
    || leaf === "send_message" || leaf === "swarm" || leaf === "run_workflow"
    || leaf === "subagent" || leaf === "subagent_fork" || leaf === "task" || leaf === "agent" || agentToolPattern.test(leaf)
  ) {
    return "delegate";
  }
  if (tool.diffs?.length) return "edit";
  if (isTerminalTool(tool)) return "execute";
  if (tool.kind === "edit" || tool.kind === "delete" || tool.kind === "move") return "edit";
  if (tool.kind === "search" || tool.kind === "fetch") return "search";
  if (tool.kind === "read") return "explore";
  if (leaf === "edit" || leaf === "edit_file" || leaf === "write" || leaf === "write_file" || leaf === "apply_patch") return "edit";
  if (leaf === "grep" || leaf === "glob" || leaf === "search_web" || leaf === "web_search" || leaf === "web_fetch" || leaf === "search_marketplace") return "search";
  if (leaf === "read" || leaf === "read_file" || leaf === "read_image" || leaf === "view_image" || leaf === "list_resources" || leaf === "read_resource") return "explore";
  if (leaf === "job_list" || leaf === "job_output" || leaf === "job_kill" || leaf === "manage_task" || leaf === "schedule") return "execute";
  return "delegate";
}

export type AcpProcessItem =
  | {
    kind: "thinking";
    key: string;
    text: string;
    live: boolean;
    duration: string;
    durationMs: number;
    startedAt?: number;
    endedAt?: number;
    snippet: string;
    lineIndex: number;
  }
  | {
    kind: "tool";
    key: string;
    tool: AcpToolCall;
    target: ToolTarget;
  }
  /** 钩子的提示与回合中读到的来信：跟前后的步骤排在一起，不算进步数。 */
  | { kind: "notice"; key: string; notice: RowNotice };

export type AcpProcessSummary = {
  status: "running" | "failed" | "done";
  tickerKey: string;
  headline: string;
  detail: string;
  detailMono: boolean;
  stepCountLabel: string;
  toolCount: number;
  duration: string;
  diff?: { added: number; removed: number };
};

export type AcpBlock =
  | { kind: "text"; key: string; text: string; live: boolean; tone?: ProseTone }
  | { kind: "media"; key: string; media: AcpMediaBlock }
  | { kind: "resourceLink"; key: string; link: AcpResourceLink }
  | { kind: "browser"; key: string }
  | { kind: "tool"; key: string; tool: AcpToolCall }
  /** 发给另一个会话的消息，开始工作流，以及主会话之后对它的安排。 */
  | { kind: "send" | "flowStart" | "flowNext"; key: string; tool: AcpToolCall }
  | { kind: "plan"; key: string; id: string; text: string }
  | { kind: "notice"; key: string; notice: RowNotice }
  | {
    kind: "process";
    key: string;
    items: AcpProcessItem[];
    summary: AcpProcessSummary;
    trajectorySteps: AcpTrajectoryStep[];
    trajectorySummary: AcpTrajectorySummary;
  };

function buildAcpProcessSummary(
  items: readonly AcpProcessItem[],
  trailingLive: boolean,
  stopped: boolean,
  formatRunningTool?: (tool: AcpToolCall) => string,
): AcpProcessSummary {
  let thinkingCount = 0;
  let toolCount = 0;
  let totalDurationMs = 0;
  let hasFailed = false;
  let runningCount = 0;
  const tools: AcpToolCall[] = [];
  let activeTool: Extract<AcpProcessItem, { kind: "tool" }> | undefined;

  for (const item of items) {
    if (item.kind === "thinking") {
      thinkingCount += 1;
      if (item.live) runningCount += 1;
      if (item.durationMs > 0) totalDurationMs += item.durationMs;
      continue;
    }
    if (item.kind === "notice") continue;
    toolCount += 1;
    tools.push(item.tool);
    if (item.tool.startedAt && item.tool.endedAt && item.tool.endedAt >= item.tool.startedAt) {
      totalDurationMs += item.tool.endedAt - item.tool.startedAt;
    }
    const st = toolState(item.tool.status);
    if (st === "running" || st === "pending") {
      if (stopped) continue;
      runningCount += 1;
      activeTool = item;
    } else if (st === "failed") {
      hasFailed = true;
    }
  }

  const diff = tools.length ? diffTotals(tools) : undefined;
  const duration = totalDurationMs > 0 ? formatSeconds(totalDurationMs) : "";

  if (activeTool) {
    const parallel = runningCount >= 2;
    const rawHeadline = parallel
      ? `并行执行 ${runningCount} 项`
      : formatRunningTool
        ? formatRunningTool(activeTool.tool)
        : `正在${toolLabel(activeTool.tool)}`;
    return {
      status: "running",
      tickerKey: parallel ? `parallel:${runningCount}:${toolCount}` : `tool:${activeTool.tool.toolCallId}`,
      headline: rawHeadline.replace(/…+$/, ""),
      detail: activeTool.target.text,
      detailMono: activeTool.target.mono,
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
      toolCount,
      duration,
      diff,
    };
  }

  if (trailingLive) {
    const last = items.at(-1);
    if (last?.kind === "thinking") {
      return {
        status: "running",
        tickerKey: `thinking:${last.key}:${last.lineIndex}`,
        headline: "正在思考",
        detail: last.snippet,
        detailMono: false,
        stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
        toolCount,
        duration,
        diff,
      };
    }
    const lastTool = last?.kind === "tool" ? last : undefined;
    return {
      status: "running",
      tickerKey: `thinking:after:${items.length}`,
      headline: last?.kind === "notice" && last.notice.running ? last.notice.text : "正在思考",
      detail: lastTool ? [toolLabel(lastTool.tool), lastTool.target.text].filter(Boolean).join(" · ") : "",
      detailMono: Boolean(lastTool?.target.mono),
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
      toolCount,
      duration,
      diff,
    };
  }

  const status: "failed" | "done" = hasFailed ? "failed" : "done";
  let headline: string;
  let detail = "";
  let detailMono = false;

  if (thinkingCount > 0 && toolCount > 0) {
    headline = `思考并执行了 ${toolCount} 个步骤`;
  } else if (toolCount > 0) {
    headline = `执行了 ${toolCount} 个步骤`;
    if (toolCount === 1) {
      const onlyTool = items.find((item): item is Extract<AcpProcessItem, { kind: "tool" }> => item.kind === "tool");
      if (onlyTool) {
        detail = [toolLabel(onlyTool.tool), onlyTool.target.text].filter(Boolean).join(" · ");
        detailMono = onlyTool.target.mono;
      }
    }
  } else {
    const last = items.at(-1);
    headline = thinkingCount || last?.kind !== "notice" ? "已思考" : last.notice.text;
  }

  return {
    status,
    tickerKey: `${status}:${thinkingCount}:${toolCount}`,
    headline,
    detail,
    detailMono,
    stepCountLabel: "",
    toolCount,
    duration,
    diff,
  };
}

const stepStatusOf: Record<AcpToolState, AcpTrajectoryStep["status"]> = { running: "running", pending: "pending", failed: "error", completed: "done" };
const taskStepStatus: Record<SubagentTask["status"], AcpTrajectoryStep["status"]> = { running: "running", waiting: "running", completed: "done", failed: "error", stopped: "interrupted" };
const taskAgentStatus: Record<SubagentTask["status"], AcpTrajectoryAgent["status"]> = { running: "running", waiting: "waiting", completed: "done", failed: "error", stopped: "stopped" };

function toolDurationMs(tool: AcpToolCall): number {
  return tool.startedAt && tool.endedAt && tool.endedAt > tool.startedAt ? tool.endedAt - tool.startedAt : 0;
}

/** 子代理小块的内容：有实时任务就用它，否则从工具调用自身的状态与输出、所在回合的状态取。 */
export function trajectoryAgent(tool: AcpToolCall, turn: TurnPhase, task?: SubagentTask): AcpTrajectoryAgent | undefined {
  const info = subagentInfoFromTool(tool);
  if (!info) return undefined;
  if (task) {
    const ms = task.usage?.durationMs ?? 0;
    const output = taskResult(task);
    return {
      name: task.title,
      type: task.subagentType === task.title ? undefined : task.subagentType,
      status: taskAgentStatus[task.status],
      activity: task.activity,
      result: firstLine(output ?? "") || undefined,
      output,
      steps: task.usage?.toolUses,
      tokens: task.usage?.tokens ? formatTokens(task.usage.tokens) : undefined,
      elapsed: ms ? formatSeconds(ms) : localElapsed(task.elapsed),
    };
  }
  const agent = (status: AcpTrajectoryAgent["status"], output = "", ms = 0): AcpTrajectoryAgent => ({
    name: info.role,
    type: info.typeName,
    status,
    result: firstLine(output) || undefined,
    output: output || undefined,
    elapsed: ms ? formatSeconds(ms) : undefined,
  });
  // 还没有结果：所在回合进行中就是还在跑，被停止的就是停止；回合正常结束后等不到更多消息，已经启动的按完成算，没启动成的按停止算。
  const unsettled = (status: "running" | "waiting", phase: TurnPhase, launched: boolean) => (phase === "live" ? status : launched && !phase ? "done" : "stopped");
  const state = toolState(tool.status);
  const output = subagentOutput(tool);
  if (state === "failed") return agent("error", output);
  if (state !== "completed") return agent(unsettled(state === "pending" ? "waiting" : "running", turn, false), output);
  if (output || !tool.output?.trim()) return agent("done", output, toolDurationMs(tool));
  // 只有启动回执：子代理还在后台跑。
  return agent(unsettled("running", turn, true));
}

export type AcpBlockContext = {
  directory?: string;
  /** 所在回合的状态。 */
  turn?: TurnPhase;
  /** 说完之后内核又自己接着做了（`continuedTurns`）。 */
  continued?: boolean;
  browserToolIds?: ReadonlySet<string>;
  formatRunningTool?: (tool: AcpToolCall) => string;
  taskOf?: (toolCallId: string) => SubagentTask | undefined;
  taskName?: TaskNameOf;
};

/** 单独成块的会话工具：发出的消息与工作流的安排。工作流没有做成的（被拒绝、写错了）留在步骤里，那里看得到原因。 */
function sessionBlockOf(tool: AcpToolCall, turn: TurnPhase): "send" | "flowStart" | "flowNext" | null {
  if (sessionCallOf(tool)?.name === "sessionSend") return "send";
  const flow = flowCallOf(tool);
  if (!flow) return null;
  const state = toolState(tool.status);
  const waits = turn === "live" && (state === "running" || state === "pending");
  return flow.result || waits ? (flow.starts ? "flowStart" : "flowNext") : null;
}

/**
 * 把一条助手消息拆成显示块：连续的思考与工具调用合并成一个默认折叠的过程块（`process`），
 * 仅在正文、计划、过程提示、媒体、资源链接、浏览器预览、生图占位卡、发给其他会话的消息与工作流处切开。
 */
export function buildAcpBlocks(
  message: RowMessage,
  live: boolean,
  { directory, turn, continued = false, browserToolIds, formatRunningTool, taskOf, taskName }: AcpBlockContext = {},
): AcpBlock[] {
  const parts = message.parts?.length ? message.parts : message.text ? [{ type: "text" as const, text: message.text }] : [];
  const tones = proseTones(parts, live && !message.closed, continued);
  const blocks: AcpBlock[] = [];
  let processItems: AcpProcessItem[] = [];
  let processKeySeed = "";
  let browserEmitted = false;

  const flushProcess = (trailing: boolean) => {
    if (!processItems.length) return;
    const trailingLive = trailing && live;
    const summary = buildAcpProcessSummary(processItems, trailingLive, turn === "stopped", formatRunningTool);
    const trajectorySteps: AcpTrajectoryStep[] = processItems.map(item => {
      if (item.kind === "thinking") {
        return {
          key: item.key,
          lane: "thinking",
          kind: "thinking",
          status: item.live ? "running" : "done",
          label: item.live ? "正在思考" : "思考",
          target: item.snippet || undefined,
          targetMono: false,
          duration: item.duration || undefined,
          startedAt: item.startedAt,
          endedAt: item.endedAt,
        };
      }
      if (item.kind === "notice") {
        const { text, detail, running, failed, letter } = item.notice;
        return {
          key: item.key,
          lane: "delegate",
          kind: "tool",
          status: failed ? "error" : running && turn === "live" ? "running" : "done",
          label: text,
          icon: letter ? IconMessageReply : IconWebhook,
          expandable: Boolean(detail),
        };
      }
      const durMs = toolDurationMs(item.tool);
      const task = taskOf?.(item.tool.toolCallId);
      const state = toolState(item.tool.status);
      const interrupted = turn === "stopped" && (state === "running" || state === "pending");
      return {
        key: item.key,
        lane: resolveAcpToolLane(item.tool),
        kind: "tool",
        // 转入后台的命令早已返回，按任务自己的状态显示。
        status: task?.kind === "background" ? taskStepStatus[task.status] : interrupted ? "interrupted" : stepStatusOf[state],
        label: toolLabel(item.tool),
        target: item.target.text || undefined,
        targetMono: item.target.mono,
        path: item.target.path,
        hint: item.target.hint,
        icon: toolIcon(item.tool),
        agent: trajectoryAgent(item.tool, turn, task),
        diff: diffTotals([item.tool]),
        duration: durMs > 0 ? formatSeconds(durMs) : undefined,
        durationMs: durMs || undefined,
        startedAt: item.tool.startedAt,
        endedAt: item.tool.endedAt,
      };
    });
    const trajectorySummary: AcpTrajectorySummary = {
      status: summary.status === "failed" ? "error" : summary.status,
      tickerKey: summary.tickerKey,
      headline: summary.headline,
      detail: summary.detail || undefined,
      detailMono: summary.detailMono,
      stepCountLabel: summary.stepCountLabel || undefined,
      toolCount: summary.toolCount,
      duration: summary.duration || undefined,
      diff: summary.diff,
    };
    blocks.push({
      kind: "process",
      key: `${message.id}:process:${processKeySeed}`,
      items: processItems,
      summary,
      trajectorySteps,
      trajectorySummary,
    });
    processItems = [];
    processKeySeed = "";
  };

  parts.forEach((part, index) => {
    if (part.type === "tool") {
      if (browserToolIds?.has(part.tool.toolCallId)) {
        if (!browserEmitted) {
          flushProcess(false);
          blocks.push({ kind: "browser", key: `${message.id}:browser` });
          browserEmitted = true;
        }
        return;
      }
      if (isActiveImageGenTool(part.tool)) {
        flushProcess(false);
        blocks.push({ kind: "tool", key: part.tool.toolCallId, tool: part.tool });
        return;
      }
      const session = sessionBlockOf(part.tool, turn);
      if (session) {
        flushProcess(false);
        blocks.push({ kind: session, key: part.tool.toolCallId, tool: part.tool });
        return;
      }
      if (!processKeySeed) processKeySeed = part.tool.toolCallId;
      processItems.push({
        kind: "tool",
        key: part.tool.toolCallId,
        tool: part.tool,
        target: toolTargetInfo(part.tool, directory, taskName),
      });
      return;
    }
    if (part.type === "notice" && (part.kind === "hook" || (part.letter === "turn" && part.kind !== "warning"))) {
      if (!processKeySeed) processKeySeed = part.id;
      processItems.push({ kind: "notice", key: `${message.id}:notice:${part.id}`, notice: part });
      return;
    }
    if (part.type === "thinking") {
      if (!part.text.trim()) return;
      const key = `${message.id}:t${index}`;
      if (!processKeySeed) processKeySeed = `t${index}`;
      const isLive = live && index === parts.length - 1 && !part.endedAt;
      const durationMs = part.startedAt && part.endedAt ? Math.max(0, part.endedAt - part.startedAt) : 0;
      const snippet = extractThinkingSnippet(part.text);
      processItems.push({
        kind: "thinking",
        key,
        text: part.text,
        live: isLive,
        duration: durationMs > 0 ? formatSeconds(durationMs) : "",
        durationMs,
        startedAt: part.startedAt,
        endedAt: part.endedAt,
        snippet: snippet?.text ?? "",
        lineIndex: snippet?.lineIndex ?? 0,
      });
      return;
    }
    flushProcess(false);
    if (part.type === "media") {
      blocks.push({ kind: "media", key: `${message.id}:media:${index}`, media: part.media });
    } else if (part.type === "resourceLink") {
      blocks.push({ kind: "resourceLink", key: `${message.id}:link:${index}`, link: part.link });
    } else if (part.type === "plan") {
      blocks.push({ kind: "plan", key: `${message.id}:plan:${part.id}`, id: part.id, text: part.text });
    } else if (part.type === "notice") {
      blocks.push({ kind: "notice", key: `${message.id}:notice:${part.id}`, notice: part });
    } else if (part.text) {
      blocks.push({ kind: "text", key: `${message.id}:${index}`, text: part.text, live: live && index === parts.length - 1, tone: tones[index] });
    }
  });
  flushProcess(true);
  return blocks;
}
