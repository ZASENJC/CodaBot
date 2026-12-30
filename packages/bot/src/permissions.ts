import { blockedShellCommand, isSettingsTarget, reviewShellCommand, reviewShellDanger, reviewShellDeletion, shellDangerCodes, shellOpaqueCodes, shellRiskCodeLabels } from "./shell.ts";

export type BotSender = { id: string; name: string; owner: boolean };

// 应用内对话只有本机主人能打开，固定视为主人；连接器（如 QQ）按插件里绑定的主人账号判定，其他人只能聊天。
export const appOwner: BotSender = { id: "owner", name: "主人", owner: true };

// 宿主实现这些工具；名称是核心提示词与宿主之间的约定。bot 自己干活，只在主人明确要求时带主人去 Work 打开工程；
// workbench 在后台的 Work 工作台里操作最近工程，主人正在页面上对话时才有。
export const harnessTools = { list: "listProjects", open: "openInHarness", workbench: "workbench" } as const;
// Coda for Science 科研工具：文献检索与追踪、Zotero 只读桥接、论文工作区管理、知识库检索/导入、绘图留痕与界面升舱。
export const scienceTools = {
  literatureSearch: "literatureSearch",
  literatureFeed: "literatureFeed",
  zoteroLibrary: "zoteroLibrary",
  listScienceProjects: "listScienceProjects",
  createScienceProject: "createScienceProject",
  scienceKnowledge: "scienceKnowledge",
  scienceManuscript: "scienceManuscript",
  runScienceFigure: "runScienceFigure",
  scienceOcrWorkflow: "scienceOcrWorkflow",
  openInScience: "openInScience",
} as const;
// Coda for Work 协作空间原生工具包（设计 workWorkspaceToolkitDesign §2，唯一工具目录在 crates/codaWork/src/toolCatalog.rs）：
// 只读检索、团队内写入（CAS / 待审提案）、执行器强制主人授权卡的高风险写入，以及仅本机主人对话的 CF 部署与页面跳转。
export const workspaceTools = {
  list: "workspaceList",
  overview: "workspaceOverview",
  search: "workspaceSearch",
  docList: "workspaceDocList",
  docRead: "workspaceDocRead",
  docRevisions: "workspaceDocRevisions",
  kbSearch: "workspaceKbSearch",
  kbProposals: "workspaceKbProposals",
  todoList: "workspaceTodoList",
  surveyList: "workspaceSurveyList",
  surveyRead: "workspaceSurveyRead",
  surveySummary: "workspaceSurveySummary",
  surveyResponses: "workspaceSurveyResponses",
  surveyExportCsv: "workspaceSurveyExportCsv",
  attachmentRead: "workspaceAttachmentRead",
  memberList: "workspaceMemberList",
  cacheSync: "workspaceCacheSync",
  docDraft: "workspaceDocDraft",
  docSave: "workspaceDocSave",
  docLock: "workspaceDocLock",
  docVerify: "workspaceDocVerify",
  spaceUpsert: "workspaceSpaceUpsert",
  kbPropose: "workspaceKbPropose",
  todoUpsert: "workspaceTodoUpsert",
  surveyUpsert: "workspaceSurveyUpsert",
  surveyValidity: "workspaceSurveyValidity",
  docDelete: "workspaceDocDelete",
  docRestore: "workspaceDocRestore",
  docShare: "workspaceDocShare",
  todoDelete: "workspaceTodoDelete",
  surveyImportCsv: "workspaceSurveyImportCsv",
  attachmentUpload: "workspaceAttachmentUpload",
  cfPreflight: "workspaceCfPreflight",
  cfDeploy: "workspaceCfDeploy",
  openInWorkspace: "openInWorkspace",
} as const;
// 远程 VPS（Coda Harness）原生工具：只在本机桌面主人的页面回合展开，控制权与对话框授权由宿主执行器强制。
export const vpsTools = {
  listSessions: "vpsListSessions",
  terminalOpen: "vpsTerminalOpen",
  terminalTakeover: "vpsTerminalTakeover",
  terminalSnapshot: "vpsTerminalSnapshot",
  terminalSend: "vpsTerminalSend",
  terminalWait: "vpsTerminalWait",
  agentTranscript: "vpsAgentTranscript",
  exec: "vpsExec",
  syncStatus: "vpsSyncStatus",
  syncHandoff: "vpsSyncHandoff",
  worktreeOpen: "vpsWorktreeOpen",
  hostConnect: "vpsHostConnect",
  filesList: "vpsFilesList",
  fileRead: "vpsFileRead",
  filesTransfer: "vpsFilesTransfer",
  filesMkdir: "vpsFilesMkdir",
  filesDelete: "vpsFilesDelete",
  portsList: "vpsPortsList",
  portForward: "vpsPortForward",
  gitReview: "vpsGitReview",
  syncDetail: "vpsSyncDetail",
  syncControl: "vpsSyncControl",
  syncResolve: "vpsSyncResolve",
  worktreeArchive: "vpsWorktreeArchive",
} as const;
// bot 之间协作：查看其他 bot、读它们的对话、互发消息、群聊协作中在群里发言与等待其他成员的消息、跨 bot 复制文件，
// 以及管理自己的例行任务、绑定插件、角色人设、角色头像与绑定工作区文件夹。
export const botTools = {
  list: "listBots",
  read: "readBotChat",
  message: "messageBot",
  replyInGroup: "replyInGroup",
  interruptGroupMember: "interruptGroupMember",
  copy: "copyBotFile",
  routine: "routine",
  plugins: "botPlugins",
  persona: "botPersona",
  avatar: "botAvatar",
  workspace: "botWorkspace",
  groupMembers: "botGroupMembers",
  plan: "todoPlan",
} as const;
// bash 在 Coda 专属目录里跑命令；otherMemory 读取本机其他 Agent（Claude Code、Codex 等）的记忆文件，供整理进全局记忆；
// listAppOperations 与 appOperation 查询和执行应用管理操作，仅对本机主人开放。
export const hostTools = {
  bash: "bash",
  otherMemory: "otherAgentMemory",
  listAppOperations: "listAppOperations",
  appOperation: "appOperation",
} as const;

// 每个 Coda 常驻的基础工具插件（读写自己工作区、通用文档引擎、向主人提问、画布占位、插件构建器）；其余工具插件与技能按 Coda 独立绑定。
export const coreBotToolPlugins = ["files", "documents", "askUser", "canvas", "pluginBuilder"] as const;
// 连接器插件（IM 连接器与权限连接器）：安装并启用后所有 Coda 都能用，不进 Coda 的插件绑定。
// IM 连接器收到的消息只交给插件设置里指定的接收 Coda（缺省主 Coda），见 docs/imConnectorDesign.md。
export const connectorBotToolPlugins = ["qqOfficial", "permissionConnector"] as const;
export type BotPlugins = { tools: string[]; skills: string[] };

// 内置工具插件与它导出的工具名映射：宿主结合运行时已安装的 .tool.js 与此表做按 Coda 绑定过滤与同回合热展开。
export const builtinToolPlugins: Readonly<Record<string, readonly string[]>> = {
  files: ["read", "write", "edit", "ls", "glob", "grep", "downloadImage"],
  documents: ["docInspect", "docRead", "docRender", "docEdit", "docCreate", "docProposeChanges"],
  askUser: ["askUser"],
  lifeLedger: ["lifeLedger"],
  lifeReview: ["lifeReview"],
  lifeNotes: ["lifeNotes"],
  lifeAgenda: ["lifeAgenda"],
  lifeInbox: ["lifeInbox"],
  lifePlans: ["lifePlans"],
  lifeErrands: ["lifeErrands"],
  lifePlaces: ["lifePlaces"],
  lifeBelongings: ["lifeBelongings"],
  lifeCollection: ["lifeCollection"],
  canvas: [
    "getCanvas", "findCanvasNodes", "getCanvasNodes", "getCanvasEdges", "getNodeTools",
    "addCanvas", "switchCanvas", "renameCanvas", "addNode", "deleteNodes", "moveNodes",
    "renameNodes", "connectNodes", "deleteEdges", "selectNodes", "arrangeCanvas", "fitCanvas", "nodeTools",
  ],
  webSearch: ["web_search"],
  webFetch: ["web_fetch"],
  browser: ["browser"],
  ffmpeg: ["ffmpeg", "ffprobe", "transcribeAudio"],
  mediaGeneration: [
    "generateImage", "generateVideo", "generateAudio", "generateMusic", "listMediaModels", "getMediaStatus",
    "getMusicStatus", "stopMusic", "recoverMusic", "listMusicWorks", "getMusicConnection",
    "resolveMusicBilibili", "extractMusicBilibili", "createMusicUpload", "sendMusicUpload", "getMusicUpload", "removeMusicUpload",
  ],
  skillOperator: ["skillOperator"],
  pluginBuilder: ["pluginBuilder"],
  fishPet: ["fishPet"],
  biliEyes: ["biliEyes"],
  mailbox: ["mailbox"],
  qqOfficial: ["qqOfficial"],
  permissionConnector: ["permissionConnector"],
  workspace: Object.values(workspaceTools),
  notionImport: [],
  harnessRemote: Object.values(vpsTools),
};

export type BuiltinPluginKind = "tool" | "node" | "ext" | "skill" | "agent";
export const builtinNodePlugins = [
  "audioGenerationNode", "audioNode", "director3dNode", "fileNode", "frameAnalysisNode",
  "imageGenerationNode", "imageNode", "textNode", "videoGenerationNode", "videoNode",
] as const;
export const builtinExtPlugins = [
  "ext-canvasNode", "ext-excel", "ext-image", "ext-md", "ext-media", "ext-pdf", "ext-ppt", "ext-txt", "ext-word",
] as const;
export const builtinSkillPlugins = ["canvas", "episodeWorkflow", "memoryImport", "workflow"] as const;
export const builtinTeamPlugins = ["storyboardTeam"] as const;

// 保留名只用于防止同名覆盖。退役工具不再导出，但其配置和历史绑定仍属于原工具。
export const reservedPluginNames: Readonly<Record<BuiltinPluginKind, readonly string[]>> = {
  tool: [...Object.keys(builtinToolPlugins), "qqOnebot", "assetOperator"],
  node: builtinNodePlugins,
  ext: builtinExtPlugins,
  skill: builtinSkillPlugins,
  agent: builtinTeamPlugins,
};

const staticBuiltinLowerSets: Readonly<Record<BuiltinPluginKind, ReadonlySet<string>>> = {
  tool: new Set(reservedPluginNames.tool.map(item => item.toLowerCase())),
  node: new Set(reservedPluginNames.node.map(item => item.toLowerCase())),
  ext: new Set(reservedPluginNames.ext.map(item => item.toLowerCase())),
  skill: new Set(reservedPluginNames.skill.map(item => item.toLowerCase())),
  agent: new Set(reservedPluginNames.agent.map(item => item.toLowerCase())),
};

export function isStaticBuiltinPlugin(kind: BuiltinPluginKind, name: string): boolean {
  const trimmed = name.trim().toLowerCase();
  return trimmed.length > 0 && staticBuiltinLowerSets[kind].has(trimmed);
}

// 只有主人能让 bot 用工具（harness、bot 间协作、例行任务、终端、文件与插件工具等全部工具）；连接器里的其他人一个工具也没有，只能聊天。
// 权限在核心统一判定，宿主和插件不能放宽。
export function toolsForSender<T extends { name: string }>(tools: readonly T[], sender: BotSender): T[] {
  return sender.owner ? [...tools] : [];
}

// 生成媒体的工具（工具 → 卡上的动作）：主人在对话里时，每次生成前由宿主弹模型选择卡，列出这类可用的模型，由主人选；
// 选中即授权这次生成，本轮再用同一模型做同类生成不再询问。没有提问通道（转达、例行任务）时照常按权限审查。
export const modelChoiceTools: Readonly<Record<string, string>> = {
  generateImage: "生成图片", generateVideo: "生成视频", generateAudio: "生成音频", generateMusic: "生成音乐",
};

type ModelArgs = { modelId?: unknown; input?: { modelId?: unknown } };

// 音乐的模型在 input 里，其他生成工具在顶层。
export function requestedModelId(name: string, params: unknown): string | undefined {
  const args = (params && typeof params === "object" ? params : {}) as ModelArgs;
  const id = name === "generateMusic" ? args.input?.modelId : args.modelId;
  return typeof id === "string" && id ? id : undefined;
}

export function withModelId(name: string, params: unknown, modelId: string): Record<string, unknown> {
  const args = (params && typeof params === "object" ? params : {}) as Record<string, unknown>;
  if (name !== "generateMusic") return { ...args, modelId };
  const input = args.input && typeof args.input === "object" ? args.input : {};
  return { ...args, input: { ...input, modelId } };
}

// 授权卡的选项：“本轮都允许”在这次回复内对同一工具的同类操作不再询问；跳过或其他回答都算拒绝。
export const permissionChoices = { allow: "允许", allowTurn: "本轮都允许", deny: "拒绝" } as const;
// blocked：任何模式都不执行，也不弹授权卡（Hermes 的 hardline）。
export type ToolReview = { allow: true } | { allow: false; reason: string; blocked?: true; requireConfirmation?: true };

// 权限模式，参照 Hermes（smart / manual / off）与 Grok Bot（Auto Review / 每次询问 / 总是允许），主人在 Coda 输入框里切换，所有 Coda 共用：
// - auto 自动（默认）：日常操作直接做，只在消耗算力、删除覆盖、提权、对外发送、接触凭据、写到工作区外这类有后果的操作前询问。
// - ask 手动确认：只读操作直接执行，普通写入与外部副作用要先问。
// - full 完全访问：已确定的操作直接执行，读过远端输出的回合也不再逐次确认；硬性禁止的命令拒绝，不确定目标的删除与远程联调来信回合的本机操作仍须逐次确认。
export const permissionModes = ["auto", "ask", "full"] as const;
export type PermissionMode = (typeof permissionModes)[number];
export const defaultPermissionMode: PermissionMode = "auto";
export const permissionModeLabels: Record<PermissionMode, { label: string; description: string }> = {
  auto: { label: "智能授权", description: "日常操作直接执行，敏感操作结合你的本轮要求判断" },
  ask: { label: "手动确认", description: "查看文件和搜索直接执行，写入、发送和运行程序前询问" },
  full: { label: "完全访问", description: "通常直接执行；删除目标不确定时仍须确认，已知破坏性命令拒绝执行" },
};
export function parsePermissionMode(value: unknown): PermissionMode {
  return permissionModes.includes(value as PermissionMode) ? value as PermissionMode : defaultPermissionMode;
}

// 可供智能授权直接执行的基础工具。手动确认在此前检查写入与跨会话操作。
const autoTools = new Set<string>([
  harnessTools.list, harnessTools.open,
  scienceTools.literatureSearch, scienceTools.literatureFeed, scienceTools.listScienceProjects, scienceTools.openInScience,
  workspaceTools.list, workspaceTools.overview, workspaceTools.search, workspaceTools.docList, workspaceTools.docRead,
  workspaceTools.docRevisions, workspaceTools.kbSearch, workspaceTools.kbProposals, workspaceTools.todoList,
  workspaceTools.surveyList, workspaceTools.surveyRead, workspaceTools.surveySummary, workspaceTools.surveyResponses,
  workspaceTools.surveyExportCsv, workspaceTools.attachmentRead, workspaceTools.memberList, workspaceTools.openInWorkspace,
  vpsTools.listSessions, vpsTools.terminalSnapshot, vpsTools.terminalWait, vpsTools.agentTranscript, vpsTools.syncStatus,
  vpsTools.filesList, vpsTools.fileRead, vpsTools.portsList, vpsTools.gitReview, vpsTools.syncDetail,
  ...Object.values(botTools).filter(name => name !== botTools.workspace && name !== botTools.interruptGroupMember),
  hostTools.listAppOperations,
  // loadTools 只在本会话内展开已有的折叠工具组（追加一条 codaToolGroups 会话条目），不读写工作区外的内容，也不执行任何被展开的工具；
  // 展开后的每个工具照常逐次审查。updateGoal 只能把当前活动目标推向终态（complete / blocked），不读写工作区。两者均归为「只动会话自身」，任何模式直接放行。
  "loadTools", "updateGoal", "memory",
  "read", "ls", "glob", "grep", "docInspect", "docRead", "docRender", "runtimeInfo", "currentLocation", "nearbyPlaces", "planRoute", "localWeather", "write", "edit", "downloadImage", "getDocument", "web_search", "web_fetch", "askUser", "ffprobe",
  "listMediaModels", "getMediaStatus", "getMusicStatus", "getMusicConnection", "listMusicWorks", "getMusicUpload", "stopMusic",
]);
// 空转熔断使用的只读工具白名单（docs/sessionGoalDesign.md §4.2）：
// 仅收录只读取、不改工作区与全局状态、不产生外部副作用的工具，以及只与主人对话或只动会话自身的 askUser / loadTools / todoPlan；
// 明确不包含 bash、write、edit、downloadImage、memory、appOperation（以及 v2 插件与外部 MCP），由 policyAdapter 经 botToolPolicy 带回 Rust 宿主。
export const readOnlyTools: readonly string[] = [
  "read", "ls", "glob", "grep", "docInspect", "docRead", "docRender",
  "runtimeInfo", "currentLocation", "nearbyPlaces", "planRoute", "localWeather", "getDocument", "web_search", "web_fetch", "ffprobe",
  "listMediaModels", "getMediaStatus", "getMusicStatus", "getMusicConnection", "listMusicWorks", "getMusicUpload",
  hostTools.listAppOperations,
  "askUser", "loadTools", botTools.plan,
  harnessTools.list,
  "getCanvas", "findCanvasNodes", "getCanvasNodes", "getCanvasEdges", "getNodeTools",
  botTools.list, botTools.read,
  scienceTools.literatureSearch, scienceTools.literatureFeed, scienceTools.zoteroLibrary, scienceTools.listScienceProjects,
  workspaceTools.list, workspaceTools.overview, workspaceTools.search, workspaceTools.docList, workspaceTools.docRead,
  workspaceTools.docRevisions, workspaceTools.kbSearch, workspaceTools.kbProposals, workspaceTools.todoList,
  workspaceTools.surveyList, workspaceTools.surveyRead, workspaceTools.surveySummary, workspaceTools.surveyResponses,
  workspaceTools.surveyExportCsv, workspaceTools.attachmentRead, workspaceTools.memberList,
  vpsTools.listSessions, vpsTools.terminalSnapshot, vpsTools.terminalWait, vpsTools.agentTranscript, vpsTools.syncStatus,
  vpsTools.filesList, vpsTools.fileRead, vpsTools.portsList, vpsTools.gitReview, vpsTools.syncDetail,
];
// 消耗算力类工具；subAgent 同属「消耗算力」类，由 reviewSubAgent() 单独区分 context: "fork" 文案。
const costTools = new Set<string>(["generateImage", "generateVideo", "generateAudio", "generateMusic"]);
const browserTaskReason = "会让浏览器执行模型自动连续操作外部网页（最多 30 步），消耗算力";
// 自动模式下也直接放行的工具：浏览器用独立的临时资料（不带主人的登录），FFmpeg 与音频转写只在工作区里读写，文档面板、B 站解析、音乐任务恢复、桌宠互动与只读 Zotero 文献库。
const autoModeTools = new Set<string>([
  "browser", "ffmpeg", "transcribeAudio", "openDocument", "writeDocument", "switchPanel",
  "recoverMusic", "resolveMusicBilibili", "fishPet", "biliEyes",
  scienceTools.zoteroLibrary, botTools.interruptGroupMember,
]);
// QQ 官方机器人只读或保存到工作区的动作：自动模式下直接放行，对外发送消息需主人确认。
// 这里的 connect 只指不带参数的重连；带参数的见下方 changesQqConnection。
const qqOfficialReadOnlyActions = new Set<string>(["status", "connect", "listContacts", "readMessages", "readGroupMemory", "downloadImage", "proactiveCheck"]);
// 改凭据、沙箱或主人账号，以及重新扫码绑定，都会换掉 QQ 上谁算主人、消息从哪里来：自动与每次询问模式都要主人授权，完全访问除外。
const qqConnectionFields: Readonly<Record<string, readonly string[]>> = {
  qqOfficial: ["appId", "appSecret", "ownerOpenid", "sandbox"],
};
const qqConnectionReason = "会更改 QQ 连接、凭据或主人账号";

function changesQqConnection(name: string, args: Record<string, unknown>) {
  return args.action === "startQr" || (args.action === "connect" && (qqConnectionFields[name] ?? []).some(field => args[field] !== undefined));
}
// 工作台里只读或只改视图的操作；其他操作会改动工程内容，节点函数可能消耗算力。
const workbenchViewOperations = new Set<string>(["getCanvas", "findCanvasNodes", "getCanvasNodes", "getCanvasEdges", "getNodeTools", "selectNodes", "fitCanvas"]);
const canvasToolSet = new Set<string>(builtinToolPlugins.canvas);

type ToolArgs = { name?: unknown; action?: unknown; scope?: unknown; operation?: unknown; command?: unknown };
export type ReviewToolOptions = {
  isReadOnlyAppOperation?: (operationName: string) => boolean;
  isBuiltinPlugin?: (kind: BuiltinPluginKind, name: string) => boolean;
  isBuiltinTeamContext?: boolean;
  protectedPluginPaths?: readonly string[];
  workspace?: string;
  home?: string;
  // 本回合已读过远端终端、网页或其他外部不可信内容（回合污点）：本机高风险操作改为每次都须主人确认，见 reviewTaintedTurn。
  tainted?: boolean;
};

function normalizeLookupPath(raw: string, workspace?: string, home?: string): string {
  let forward = raw.trim().replaceAll("\\", "/").replace(/^\/(?:mnt\/|cygdrive\/)?([a-z])(?=\/|$)/i, "$1:");
  if (!forward) return "";
  const cleanHome = home ? home.trim().replaceAll("\\", "/").replace(/^\/(?:mnt\/|cygdrive\/)?([a-z])(?=\/|$)/i, "$1:").replace(/\/+$/, "") : "";
  if (cleanHome) {
    forward = forward
      .replace(/\$(?:\{(?:HOME|USERPROFILE)\}|(?:HOME|USERPROFILE)\b|env:USERPROFILE\b)|%USERPROFILE%/gi, cleanHome)
      .replace(/^~(?=\/|$)/, cleanHome);
  }
  const joined = /^(?:\/|[a-z]:)/i.test(forward)
    ? forward
    : workspace
      ? `${workspace.trim().replaceAll("\\", "/").replace(/\/+$/, "")}/${forward}`
      : "";
  if (!joined) return "";
  const stack: string[] = [];
  for (const part of joined.split("/")) {
    if (!part || part === ".") continue;
    if (part === ".." && stack.length && stack.at(-1) !== "..") stack.pop();
    else stack.push(part);
  }
  return `${joined.startsWith("/") ? "/" : ""}${stack.join("/")}`.replace(/\/$/, "").toLowerCase();
}

function extractArchivePluginBase(rawFileOrUrl: unknown, stripSuffix: RegExp): string {
  if (typeof rawFileOrUrl !== "string" || !rawFileOrUrl.trim()) return "";
  let tail = rawFileOrUrl.trim();
  if (/^https?:\/\//i.test(tail) && URL.canParse(tail)) {
    try {
      tail = decodeURIComponent(new URL(tail).pathname.split("/").at(-1) ?? "");
    } catch { return ""; }
  } else {
    tail = tail.replaceAll("\\", "/").split("/").at(-1) ?? "";
  }
  return tail.replace(stripSuffix, "").trim();
}

function blockedBuiltinPluginMutation(
  name: string,
  args: ToolArgs & Record<string, unknown>,
  options?: ReviewToolOptions,
): string | undefined {
  const isBuiltin = (kind: BuiltinPluginKind, candidate: unknown): boolean => {
    if (typeof candidate !== "string" || !candidate.trim()) return false;
    return isStaticBuiltinPlugin(kind, candidate) || Boolean(options?.isBuiltinPlugin?.(kind, candidate.trim()));
  };

  if (name === "pluginBuilder") {
    const action = String(args.action ?? "");
    if (action !== "inspect") {
      const kind = args.kind === "skill" ? "skill" : args.kind === "tool" ? "tool" : undefined;
      const hit = kind ? isBuiltin(kind, args.name) : (isBuiltin("tool", args.name) || isBuiltin("skill", args.name));
      if (hit) return "禁止改动或覆盖系统内置插件，请用新的小驼峰名称新建独立插件";
    }
  }

  if (name === "skillOperator" && (args.action === "create" || args.action === "update")) {
    if (isBuiltin("skill", args.name)) {
      return "禁止修改或同名覆盖系统内置技能，请用新的小驼峰名称新建独立技能";
    }
  }

  if (name === "teamResources" && args.action === "write" && options?.isBuiltinTeamContext) {
    return "禁止修改系统内置团队的私有资料或指令";
  }

  if (name === hostTools.appOperation) {
    const opName = String(args.name ?? "");
    const p = (args.parameters && typeof args.parameters === "object" ? args.parameters : {}) as Record<string, unknown>;
    if (opName === "uninstallTool" && isBuiltin("tool", p.name)) return "禁止卸载系统内置工具插件";
    if (opName === "uninstallNode" && isBuiltin("node", p.name)) return "禁止卸载系统内置节点插件";
    if (opName === "uninstallSkill" && isBuiltin("skill", p.name)) return "禁止卸载系统内置技能";
    if (opName === "uninstallTeam" && isBuiltin("agent", p.name)) return "禁止卸载系统内置团队";
    if ((opName === "createSkillFile" || opName === "saveSkillFile" || opName === "moveSkillFile") && isBuiltin("skill", p.name)) {
      return "禁止修改系统内置技能的文件";
    }
    if ((opName === "saveTeamFile" || opName === "connectRemoteTeam") && isBuiltin("agent", p.name)) {
      return "禁止修改或覆盖系统内置团队";
    }
    if (opName === "installTool") {
      const fromFile = extractArchivePluginBase(p.fileName, /\.tool\.js$/i) || extractArchivePluginBase(p.url, /\.tool\.js$/i);
      const overwriteBundled = (p.force === true || p.source !== undefined || p.url !== undefined) && isBuiltin("tool", p.name);
      if (overwriteBundled || isBuiltin("tool", fromFile)) return "禁止覆盖或改动系统内置工具插件";
    }
    if (opName === "installNode") {
      const fromFile = extractArchivePluginBase(p.fileName, /\.umd\.js$/i) || extractArchivePluginBase(p.url, /\.umd\.js$/i);
      if (isBuiltin("node", fromFile)) return "禁止覆盖或改动系统内置节点插件";
    }
    if (opName === "installSkill") {
      const fromFile = extractArchivePluginBase(p.fileName, /(?:\.skill)?\.(?:zip|tar\.gz|tgz|tar|md)$/i)
        || extractArchivePluginBase(p.url, /(?:\.skill)?\.(?:zip|tar\.gz|tgz|tar|md)$/i);
      if (isBuiltin("skill", fromFile)) return "禁止覆盖或改动系统内置技能";
    }
    if (opName === "installTeam") {
      const fromFile = extractArchivePluginBase(p.fileName, /\.agent\.zip$/i) || extractArchivePluginBase(p.url, /\.agent\.zip$/i);
      if (isBuiltin("agent", fromFile)) return "禁止覆盖或改动系统内置团队";
    }
    if (opName === "setToolEnabled" && p.enabled === false && typeof p.name === "string") {
      const targetLower = p.name.trim().toLowerCase();
      if ((coreBotToolPlugins as readonly string[]).some(core => core.toLowerCase() === targetLower)) {
        return "禁止停用 Coda 核心基础工具插件";
      }
    }
  }

  const mutatingFileCall = name === "write" || name === "edit"
    || (name === "workspaceFiles" && !["list", "readBinary"].includes(String(args.action ?? "")));
  if (mutatingFileCall) {
    for (const rawField of [args.path, args.target]) {
      if (typeof rawField !== "string" || !rawField.trim()) continue;
      const cleanRel = rawField.trim().replaceAll("\\", "/").replace(/^(?:\.\/)+/, "");
      const relSkillMatch = /^(?:\.\.\/)?skill\/([^/]+)(?:\/|$)/i.exec(cleanRel);
      if (relSkillMatch?.[1] && isBuiltin("skill", relSkillMatch[1])) {
        return "禁止在工作区创建或修改同名内置技能";
      }
      if (/skill\.md$/i.test(cleanRel) && typeof args.content === "string") {
        const fmMatch = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/.exec(args.content.replace(/^\uFEFF/, ""));
        const fmName = fmMatch ? /^\s*name\s*:\s*["']?([^"'\r\n#]+?)["']?\s*$/m.exec(fmMatch[1] ?? "")?.[1] : undefined;
        if (fmName && isBuiltin("skill", fmName)) {
          return "禁止通过 SKILL.md 同名覆盖系统内置技能";
        }
      }
    }
    if (options?.protectedPluginPaths?.length) {
      const protectedLower = options.protectedPluginPaths.map(item => normalizeLookupPath(item, undefined, options.home)).filter(Boolean);
      for (const rawField of [args.path, args.target]) {
        if (typeof rawField !== "string" || !rawField.trim()) continue;
        const candidate = normalizeLookupPath(rawField, options.workspace, options.home);
        const matched = candidate ? protectedLower.find(prot => candidate === prot || candidate.startsWith(`${prot}/`)) : undefined;
        if (matched) {
          return isSettingsTarget(matched)
            ? "会改动 Coda 的设置或 IM 连接数据，这些只能由主人在设置里改"
            : "禁止修改或删除系统内置插件文件";
        }
      }
    }
  }

  return undefined;
}

function extractCommandCandidates(name: string, args: ToolArgs & Record<string, unknown>): string[] {
  if (name === hostTools.bash) return [String(args.command ?? "")];
  if (!name.startsWith("mcp_")) return [];
  const candidates: string[] = [];
  for (const [key, value] of Object.entries(args)) {
    if (typeof value === "string" && value.trim()) candidates.push(value);
    else if (key === "args" && Array.isArray(value)) {
      const joined = value.filter((item): item is string => typeof item === "string").join(" ");
      if (joined.trim()) candidates.push(joined);
    }
  }
  return candidates;
}

function summarizePluginCapabilities(raw: unknown): string[] {
  if (raw === undefined || raw === null) return [];
  if (typeof raw !== "object" || Array.isArray(raw)) return ["未知宿主能力"];
  const caps = raw as Record<string, unknown>;
  const labels: string[] = [];
  const known = new Set([
    "fs", "network", "lease", "kv", "sqlite", "ffmpeg", "asr",
    "process", "browser", "routes", "services", "log", "events",
    "secretStore", "random",
  ]);
  if (Array.isArray(caps.fs)) {
    for (const item of caps.fs) {
      if (item && typeof item === "object" && !Array.isArray(item)) {
        const entry = item as Record<string, unknown>;
        const root = String(entry.root ?? "unknown");
        const access = Array.isArray(entry.access) ? entry.access.map(String).join("/") : "";
        labels.push(`文件(${root}${access ? `:${access}` : ""})`);
      } else {
        labels.push("文件(未知)");
      }
    }
  }
  if (caps.network && typeof caps.network === "object" && !Array.isArray(caps.network)) {
    const net = caps.network as Record<string, unknown>;
    if (Array.isArray(net.origins) && net.origins.length) {
      labels.push(`网络(${net.origins.map(String).join(", ")})`);
    }
    if (net.requestOrigin === true) labels.push("网络(动态来源)");
    if (net.websocket === true) labels.push("网络(WebSocket)");
    if (Array.isArray(net.credentials) && net.credentials.length) {
      labels.push(`网络凭据(${net.credentials.map(String).join(", ")})`);
    }
  }
  if (caps.kv === true) labels.push("键值存储(kv)");
  if (caps.secretStore === true) labels.push("凭据库(secretStore)");
  if (caps.sqlite === true) labels.push("SQLite 存储(sqlite)");
  if (caps.lease === true) labels.push("工作区租约(lease)");
  if (caps.ffmpeg === true) labels.push("音视频处理(ffmpeg)");
  if (caps.asr === true) labels.push("语音转写(asr)");
  if (Array.isArray(caps.browser) && caps.browser.length) {
    labels.push(`浏览器(${caps.browser.map(String).join(", ")})`);
  }
  if (Array.isArray(caps.services) && caps.services.length) {
    labels.push(`宿主服务(${caps.services.map(String).join(", ")})`);
  }
  if (Array.isArray(caps.process) && caps.process.length) {
    labels.push(`外部程序(${caps.process.map(String).join(", ")})`);
  }
  if (Array.isArray(caps.routes) && caps.routes.length) {
    labels.push(`本地路由(${caps.routes.map(String).join(", ")})`);
  }
  if (caps.log === true) labels.push("日志(log)");
  if (caps.events === true) labels.push("事件(events)");
  if (caps.random === true) labels.push("随机数(random)");
  for (const [key, value] of Object.entries(caps)) {
    if (!known.has(key) && value !== undefined && value !== false && value !== null) {
      labels.push(`未知能力(${key})`);
    }
  }
  return labels;
}

function reviewPluginBuilderCapabilityGrant(args: Record<string, unknown>): ToolReview | null {
  const action = String(args.action ?? "");
  const kind = String(args.kind ?? "");
  const installsTool = kind === "tool" && (action === "install" || (action === "build" && args.install === true));
  if (!installsTool) return null;
  const caps = summarizePluginCapabilities(args.capabilities);
  if (!caps.length) return null;
  const pluginName = typeof args.name === "string" && args.name.trim() ? args.name.trim() : "未命名插件";
  return {
    allow: false,
    reason: `会安装并授予工具插件「${pluginName}」以下宿主能力：${caps.join("、")}`,
    requireConfirmation: true,
  };
}

function reviewPluginBuilder(args: Record<string, unknown>): ToolReview {
  const capReview = reviewPluginBuilderCapabilityGrant(args);
  if (capReview) return capReview;
  const action = String(args.action ?? "");
  if (action === "inspect") return { allow: true };
  if (action === "build" && args.install !== true) return { allow: true };
  if ((action === "build" || action === "install") && args.kind === "skill" && args.skillScope === "workspace") {
    return { allow: true };
  }
  if ((action === "build" || action === "install") && args.kind === "skill") {
    return { allow: false, reason: "会安装全局技能插件，Coda 与 Work 都会用到" };
  }
  return { allow: false, reason: "会安装并在本机后端加载执行工具插件代码" };
}

function isOutsideDirectory(candidate: string, root: string): boolean {
  return Boolean(candidate && root && candidate !== root && !candidate.startsWith(`${root}/`));
}

function resolveScienceTarget(args: ToolArgs & Record<string, unknown>, options?: ReviewToolOptions) {
  const workspace = normalizeLookupPath(options?.workspace ?? "", undefined, options?.home);
  const targetDirectory = typeof args.directory === "string" && args.directory.trim()
    ? normalizeLookupPath(args.directory, options?.workspace, options?.home)
    : workspace;
  return { workspace, targetDirectory };
}

function reviewScienceTool(
  name: string,
  args: ToolArgs & Record<string, unknown>,
  strict: boolean,
  options?: ReviewToolOptions,
): ToolReview | undefined {
  if (name === scienceTools.zoteroLibrary) {
    return { allow: false, reason: "会读取本机 Zotero 文献库题录与附件状态" };
  }
  if (name === scienceTools.createScienceProject) {
    return { allow: false, reason: "会在指定本地路径新建论文独立工作区目录" };
  }
  if (name === scienceTools.runScienceFigure) {
    const figureAction = typeof args.action === "string" && args.action.trim() ? args.action.trim() : "run";
    if (figureAction === "inspect" || figureAction === "list") return { allow: true };
    if (figureAction === "rollback" && args.mode !== "rerun") {
      const { workspace, targetDirectory } = resolveScienceTarget(args, options);
      if (strict || !workspace || (Boolean(targetDirectory) && isOutsideDirectory(targetDirectory, workspace))) {
        return { allow: false, reason: "会在论文工作区内切换科研图表活动版本" };
      }
      return { allow: true };
    }
    return { allow: false, reason: "会在论文工作区内执行科研绘图脚本（Python / R）" };
  }
  if (name === scienceTools.scienceOcrWorkflow) {
    const wfAction = String(args.action ?? "");
    if (wfAction === "status" || wfAction === "list" || wfAction === "read") return { allow: true };
    const { workspace, targetDirectory } = resolveScienceTarget(args, options);
    const outside = Boolean(workspace && targetDirectory && isOutsideDirectory(targetDirectory, workspace));
    if (wfAction === "run") {
      const reasons: string[] = [];
      if (outside) {
        reasons.push("会在当前工作区以外的论文工作区运行并落盘审校底本");
      }
      if (args.runThreePassReview === true) {
        reasons.push("会调用三个大模型执行三审三校一致表决（消耗模型额度）");
      }
      if (args.runMultimodalProofread !== false) {
        reasons.push("会调用多模态模型进行中文标黄标红审校（消耗模型额度）");
      }
      if (reasons.length) return { allow: false, reason: reasons.join("；") };
      return strict ? { allow: false, reason: "会在论文工作区内运行系统级 OCR 并落盘审校底本" } : { allow: true };
    }
    if (wfAction === "export") {
      if (outside) {
        return { allow: false, reason: "会将 OCR 审校定稿写入当前工作区以外的论文工作区" };
      }
      return strict ? { allow: false, reason: "会将 OCR 审校定稿写入论文工作区文稿或知识库" } : { allow: true };
    }
    return { allow: false, reason: "会操作论文工作区 OCR 审校工作流" };
  }
  if (name === scienceTools.scienceManuscript) {
    const msAction = String(args.action ?? "");
    if (msAction === "read" || msAction === "listSuggestions") return { allow: true };
    const { workspace, targetDirectory } = resolveScienceTarget(args, options);
    const outside = Boolean(workspace && targetDirectory && isOutsideDirectory(targetDirectory, workspace));
    if (outside) {
      return { allow: false, reason: "会在当前工作区以外的论文工作区提交文稿修改建议或新建文稿" };
    }
    if (msAction === "proposeEdit") {
      return strict
        ? { allow: false, reason: "会在论文工作区内为文稿或知识卡写入待审阅的修改建议（不覆盖原文）" }
        : { allow: true };
    }
    if (msAction === "create") {
      return strict
        ? { allow: false, reason: "会在论文工作区内新建文稿文件" }
        : { allow: true };
    }
    return { allow: false, reason: "会操作论文工作区文稿与修改建议" };
  }
  if (name !== scienceTools.scienceKnowledge) return undefined;
  const action = String(args.action ?? "");
  if (action === "search" || action === "read" || action === "list") return { allow: true };
  if (action === "saveCard") {
    return strict ? { allow: false, reason: "会在论文工作区内写入知识卡片" } : { allow: true };
  }
  if (action === "importPaper") {
    const { workspace, targetDirectory } = resolveScienceTarget(args, options);
    const reasons: string[] = [];
    if (typeof args.localPdfPath === "string" && args.localPdfPath.trim()) {
      const pdfPath = normalizeLookupPath(args.localPdfPath, targetDirectory || options?.workspace, options?.home);
      const allowedInTarget = Boolean(targetDirectory) && !isOutsideDirectory(pdfPath, targetDirectory);
      const allowedInWorkspace = Boolean(workspace) && !isOutsideDirectory(pdfPath, workspace);
      if (!pdfPath || (!allowedInTarget && !allowedInWorkspace)) {
        reasons.push("会读取本机外部路径的 PDF 并导入论文工作区");
      }
    }
    if (workspace && targetDirectory && isOutsideDirectory(targetDirectory, workspace)) {
      reasons.push("会向当前工作区以外的论文工作区目录导入文献与题录");
    }
    if (args.ocrMode !== "none") {
      reasons.push("会下载或导入文献并调用 OCR / 多模态模型解析（消耗模型额度）");
    }
    if (reasons.length) return { allow: false, reason: reasons.join("；") };
    return strict ? { allow: false, reason: "会在论文工作区内导入文献并写入题录文件" } : { allow: true };
  }
  return { allow: false, reason: "会操作论文工作区文献与知识库" };
}

// 执行器每次强制弹主人授权卡的协作空间工具（workWorkspaceToolkitDesign §2.1）：这里不重复弹卡。
const workspaceCardTools = new Set<string>([
  workspaceTools.docDelete, workspaceTools.docRestore, workspaceTools.todoDelete,
  workspaceTools.surveyImportCsv, workspaceTools.attachmentUpload,
]);
// 团队内可回滚写入（CAS 乐观锁 / 软锁 / 核验 / 分区 / 样本有效性 / 离线缓存）：严格模式询问，自动模式放行。
const workspaceWriteReasons: Record<string, string> = {
  [workspaceTools.kbPropose]: "会向协作空间运维知识库审稿箱提交待审提案（pending）",
  [workspaceTools.todoUpsert]: "会在协作空间新建或更新 TODO 便签",
  [workspaceTools.docDraft]: "会在协作空间新建文档草稿",
  [workspaceTools.docSave]: "会保存协作空间文档的新版本",
  [workspaceTools.docLock]: "会设置或释放协作空间文档的编辑软锁",
  [workspaceTools.docVerify]: "会把协作空间文档标记为已核验",
  [workspaceTools.spaceUpsert]: "会新建或修改协作空间分区",
  [workspaceTools.surveyValidity]: "会修改调研样本的有效性标记",
  [workspaceTools.cacheSync]: "会刷新本机的协作空间离线只读缓存",
  [workspaceTools.surveyUpsert]: "会新建或修改调研表单草稿",
  [workspaceTools.docShare]: "会关闭协作空间文档的公开分享",
};

// 这次调用一定会由执行器弹主人授权卡：强制卡工具，或触及公网暴露的条件卡（开放调研收集、开启公开分享）。
function workspaceExecutorCarded(name: string, args?: Record<string, unknown>): boolean {
  if (workspaceCardTools.has(name)) return true;
  if (name === workspaceTools.surveyUpsert) return args?.isOpen === true;
  if (name === workspaceTools.docShare) return args?.enabled === true;
  return false;
}

function reviewWorkspaceTool(name: string, strict: boolean, args?: Record<string, unknown>): ToolReview | undefined {
  // 执行器弹卡的调用这里不重复弹；条件卡工具的其余调用按普通写入分级。
  if (workspaceExecutorCarded(name, args)) return { allow: true };
  if (name === workspaceTools.cfPreflight) {
    // 预检工具参数不含明文凭据，仅在本机主人对话唤起内存态安全密码卡。
    return { allow: true };
  }
  if (name === workspaceTools.cfDeploy) {
    return {
      allow: false,
      reason: "将在 Cloudflare 账号创建 D1 数据库（以及可选 R2 存储桶）并部署在线协作空间 Worker",
      requireConfirmation: true,
    };
  }
  const reason = workspaceWriteReasons[name];
  if (reason) return strict ? { allow: false, reason } : { allow: true };
  return undefined;
}

function hasForkSubAgentTask(args: Record<string, unknown>): boolean {
  return Array.isArray(args.tasks) && args.tasks.some(
    item => Boolean(item) && typeof item === "object" && !Array.isArray(item) && (item as Record<string, unknown>).context === "fork",
  );
}

function reviewSubAgent(args: Record<string, unknown>): ToolReview {
  if (hasForkSubAgentTask(args)) {
    return {
      allow: false,
      reason: "会分叉当前对话上下文并运行子代理（context: \"fork\"，会把当前对话上下文整段交给子代理并消耗算力）",
    };
  }
  return { allow: false, reason: "会运行子代理并消耗算力" };
}

// 不可由任何权限模式（含 full）静默跳过的文档写入硬确认规则（有损放行、工作区外路径、PDF 删除页/展平表单、删除受保护复杂对象）。
function reviewDocumentWriteHardConfirmation(
  name: string,
  args: ToolArgs & Record<string, unknown>,
  options?: ReviewToolOptions,
): ToolReview | undefined {
  if (name !== "docEdit" && name !== "docCreate" && name !== "docProposeChanges") return undefined;
  if (!isInsideWorkspace(args.path, options)) {
    return { allow: false, reason: "目标文档位于当前工作区之外，需要主人确认", requireConfirmation: true };
  }
  if (name === "docEdit" && args.acceptLossy === true) {
    return {
      allow: false,
      reason: "文档编辑请求显式放行有损或含数字签名文档保存警告，需要主人确认",
      requireConfirmation: true,
    };
  }
  if (name === "docEdit" && Array.isArray(args.ops)) {
    for (const rawOp of args.ops) {
      if (!rawOp || typeof rawOp !== "object") continue;
      const opObj = rawOp as Record<string, unknown>;
      if (typeof opObj.targetPath === "string" && !isInsideWorkspace(opObj.targetPath, options)) {
        return { allow: false, reason: "目标输出文档位于当前工作区之外，需要主人确认", requireConfirmation: true };
      }
      if (Array.isArray(opObj.targetPaths)) {
        for (const tp of opObj.targetPaths) {
          if (typeof tp === "string" && !isInsideWorkspace(tp, options)) {
            return { allow: false, reason: "拆分输出文档位于当前工作区之外，需要主人确认", requireConfirmation: true };
          }
        }
      }
      if (Array.isArray(opObj.sources)) {
        for (const src of opObj.sources) {
          const p = typeof src === "string"
            ? src
            : (src && typeof src === "object" ? (src as Record<string, unknown>).path : undefined);
          if (typeof p === "string" && !isInsideWorkspace(p, options)) {
            return { allow: false, reason: "合并源文档位于当前工作区之外，需要主人确认", requireConfirmation: true };
          }
        }
      }
      if (typeof opObj.workspacePath === "string" && !isInsideWorkspace(opObj.workspacePath, options)) {
        return { allow: false, reason: "待嵌入图片位于当前工作区之外，需要主人确认", requireConfirmation: true };
      }
      if (
        opObj.element
        && typeof opObj.element === "object"
        && typeof (opObj.element as Record<string, unknown>).workspacePath === "string"
        && !isInsideWorkspace((opObj.element as Record<string, unknown>).workspacePath, options)
      ) {
        return { allow: false, reason: "待嵌入图片位于当前工作区之外，需要主人确认", requireConfirmation: true };
      }
      if (opObj.allowOpaque === true || opObj.allowSectionBreakDelete === true || opObj.confirmPreserved === true) {
        return {
          allow: false,
          reason: "文档编辑将删除受保护的复杂对象（如公式/图表/SmartArt/OLE/分节符），需要主人确认",
          requireConfirmation: true,
        };
      }
      if (opObj.op === "pdf.pageDelete") {
        const fast = opObj.mode === "fast";
        return {
          allow: false,
          reason: fast
            ? "PDF 将以快速增量方式逻辑移除页面（原页面内容仍留在文件中），需要主人确认"
            : "PDF 将删除指定页面并在保存时整份重写文档，需要主人确认",
          requireConfirmation: true,
        };
      }
      if (opObj.op === "pdf.formFill" && opObj.flatten === true) {
        return {
          allow: false,
          reason: "PDF 将展平表单字段使其不可再编辑，需要主人确认",
          requireConfirmation: true,
        };
      }
      if (opObj.op === "ppt.slideManage" && opObj.action === "delete") {
        return {
          allow: false,
          reason: "演示文稿将整页删除指定幻灯片（可能含动画、SmartArt 或复杂对象），需要主人确认",
          requireConfirmation: true,
        };
      }
    }
  }
  return undefined;
}

// 每次询问与自动模式的文档写入规则（先过硬确认检查，再按模式处理批量或跨文件操作）。
function reviewDocumentWriteTool(
  name: string,
  args: ToolArgs & Record<string, unknown>,
  strict: boolean,
  options?: ReviewToolOptions,
): ToolReview | undefined {
  if (name !== "docEdit" && name !== "docCreate" && name !== "docProposeChanges") return undefined;
  const hardConfirm = reviewDocumentWriteHardConfirmation(name, args, options);
  if (hardConfirm) return hardConfirm;
  if (name === "docEdit" && Array.isArray(args.ops)) {
    for (const rawOp of args.ops) {
      if (!rawOp || typeof rawOp !== "object") continue;
      const opObj = rawOp as Record<string, unknown>;
      if (opObj.op === "word.deleteBlocks" && Array.isArray(opObj.blockIds) && opObj.blockIds.length >= 5) {
        return {
          allow: false,
          reason: `文档编辑将批量删除 ${opObj.blockIds.length} 个块，需要主人确认`,
          requireConfirmation: true,
        };
      }
      if (opObj.op === "excel.sheetManage" && opObj.action === "delete") {
        return {
          allow: false,
          reason: "表格编辑将删除整个工作表，需要主人确认",
          requireConfirmation: true,
        };
      }
      if (
        (opObj.op === "excel.deleteRows" || opObj.op === "excel.deleteCols")
        && typeof opObj.count === "number"
        && opObj.count >= 10
      ) {
        return {
          allow: false,
          reason: `表格编辑将批量删除 ${opObj.count} ${opObj.op === "excel.deleteRows" ? "行" : "列"}，需要主人确认`,
          requireConfirmation: true,
        };
      }
      if (opObj.op === "word.resolveRevision" && opObj.all === true) {
        return {
          allow: false,
          reason: "文档编辑将批量接受或拒绝全部修订痕迹，需要主人确认",
          requireConfirmation: true,
        };
      }
      if (opObj.op === "excel.setRawCsvText") {
        return {
          allow: false,
          reason: "将整份覆写 CSV 原始文本内容，需要主人确认",
          requireConfirmation: true,
        };
      }
      if (
        opObj.op === "pdf.pageExtract"
        || opObj.op === "pdf.pageMerge"
        || opObj.op === "pdf.pageSplit"
      ) {
        return {
          allow: false,
          reason: "PDF 将在工作区中生成新的提取/合并/拆分文档，需要主人确认",
          requireConfirmation: true,
        };
      }
    }
  }
  if (strict) {
    if (name === "docCreate") return { allow: false, reason: "会在工作区中新建文档文件" };
    if (name === "docProposeChanges") return { allow: false, reason: "会在文档中写入原生修订追踪与批注建议" };
    return { allow: false, reason: "会修改工作区中的文档文件" };
  }
  return { allow: true };
}

const manualFileWrites = new Set(["write", "edit", "downloadImage", "copyBotFile", "ffmpeg"]);
const manualBotChanges = new Set(["botPlugins", "botPersona", "botAvatar", "botGroupMembers", "routine"]);

function manualChange(name: string, args: ToolArgs): string | undefined {
  const action = String(args.action);
  if (manualFileWrites.has(name) || (name === "workspaceFiles" && !["list", "readBinary", "remove"].includes(action))) {
    return "会向工作区写入文件";
  }
  if (name === "memory" && !taintSafeMemoryActions.has(action)) return "会修改记忆";
  if (manualBotChanges.has(name) && !["list", "get"].includes(action)) return "会修改角色或例行任务";
  if (name === "messageBot") return "会让另一位 Coda 执行任务";
  if (name === "stopMusic") return "会停止音乐任务";
  if (name === "skillOperator" && !["read", "list"].includes(action)) return "会修改技能";
  if (name === "pluginBuilder" && (action === "build" || action === "install")) return "会构建或安装插件及技能";
  return undefined;
}

function reviewStrict(name: string, args: ToolArgs & Record<string, unknown>, options?: ReviewToolOptions): ToolReview {
  if (name === "harnessProject") return args.action === "list" ? { allow: true } : { allow: false, reason: "会读取已登记的 Harness 工程及代码改动" };
  if (name === "news") return ["feed", "latest", "edition", "article"].includes(String(args.action))
    ? { allow: true } : { allow: false, reason: "会刷新资讯或修改阅读状态和笔记" };
  const { name: operationName, action, scope, operation, command } = args;
  const scienceReview = reviewScienceTool(name, args, true, options);
  if (scienceReview) return scienceReview;
  const workspaceReview = reviewWorkspaceTool(name, true, args);
  if (workspaceReview) return workspaceReview;
  if (name === "mailbox") return action === "setRule" ? { allow: false, reason: "会更改邮箱提醒规则" } : { allow: true };
  if (name === "pluginBuilder") return reviewPluginBuilder(args);
  if (name === botTools.workspace) {
    return action === "get" ? { allow: true } : { allow: false, reason: "会更改当前 Coda 绑定的工作区目录" };
  }
  if (costTools.has(name)) return { allow: false, reason: "会消耗算力" };
  if (name === "subAgent") return reviewSubAgent(args);
  if (name === "runTeam") return { allow: false, reason: "会运行多成员团队，消耗算力或连接外部团队" };
  if (name === "transcribeAudio") return { allow: false, reason: "会调用音频转写引擎识别工作区音频" };
  if (name === "openDocument" || name === "switchPanel") return { allow: false, reason: "会切换或打开 Work 页面中的文档面板" };
  if (name === "writeDocument") return { allow: false, reason: "会修改 Work 页面中打开的文档" };
  const docWriteReview = reviewDocumentWriteTool(name, args, true, options);
  if (docWriteReview) return docWriteReview;
  if (name === "workspaceFiles") return action === "remove" ? { allow: false, reason: "会删除工作区中的文件或文件夹" } : { allow: true };
  if (name === "teamResources") return action === "write" ? { allow: false, reason: "会修改全局团队的私有资料" } : { allow: true };
  if (name === hostTools.appOperation) {
    return typeof operationName === "string" && options?.isReadOnlyAppOperation?.(operationName)
      ? { allow: true }
      : { allow: false, reason: "会修改应用插件、技能、团队或会话配置" };
  }
  if (name.startsWith("mcp_")) return { allow: false, reason: "会调用外部 MCP 服务工具" };
  if (name === hostTools.bash) return reviewShellCommand(String(command ?? ""), options?.workspace);
  if (name === hostTools.otherMemory) return action === "list" ? { allow: true } : { allow: false, reason: "会读取本机其他 Agent 的记忆并交给模型" };
  if (name === harnessTools.workbench) {
    if (workbenchViewOperations.has(String(operation))) return { allow: true };
    return operation === "nodeTools" ? { allow: false, reason: "会运行工程里的节点，可能消耗算力" } : { allow: false, reason: "会改动 Work 工程的工作台" };
  }
  if (canvasToolSet.has(name)) {
    if (workbenchViewOperations.has(name)) return { allow: true };
    return name === "nodeTools" ? { allow: false, reason: "会运行工程里的节点，可能消耗算力" } : { allow: false, reason: "会改动 Work 工程的工作台" };
  }
  if (name === "browser") return { allow: false, reason: args.action === "task" ? browserTaskReason : "会启动浏览器访问外部网页" };
  if (["createMusicUpload", "sendMusicUpload", "extractMusicBilibili", "removeMusicUpload"].includes(name)) return { allow: false, reason: "会把文件上传到音乐服务或删除已上传的内容" };
  if (name === "skillOperator") {
    // 修改不指定范围时按同名优先级可能落到全局技能，按全局处理。
    const global = scope === "global" || (action === "update" && scope !== "workspace");
    return action === "list" || action === "read" || !global ? { allow: true } : { allow: false, reason: "会改动全局技能，Work 也会用到" };
  }
  if (name === "fishPet") {
    return action === "openOverlay" ? { allow: false, reason: "会在本机开启桌宠悬浮窗服务" } : { allow: true };
  }
  if (name === "qqOfficial") {
    if (changesQqConnection(name, args)) return { allow: false, reason: qqConnectionReason };
    if (qqOfficialReadOnlyActions.has(String(action))) return { allow: false, reason: "会连接或读取外部 QQ 消息" };
    return action === "setReplyPolicy" || action === "setModel"
      ? { allow: false, reason: "会修改 QQ 回复策略或对话模型配置" }
      : { allow: false, reason: "会通过 QQ 对外发送消息或互动" };
  }
  return { allow: false, reason: "可能影响工作区以外的内容" };
}

// 自动模式的规则：主人交代的事默认直接做，只拦有后果的操作（Grok Bot 的建议：发送、发布、购买、删除覆盖、改权限要先问）。
function reviewAuto(name: string, args: ToolArgs & Record<string, unknown>, options?: ReviewToolOptions): ToolReview {
  if (name === "harnessProject") return args.action === "diff" ? { allow: false, reason: "会将代码差异提供给当前模型" } : { allow: true };
  if (name === "news") return ["feed", "latest", "edition", "article"].includes(String(args.action))
    ? { allow: true } : { allow: false, reason: "会刷新资讯或修改阅读状态和笔记" };
  const { name: operationName, action, operation, command } = args;
  if (name === "mailbox") return action === "setRule" ? { allow: false, reason: "会更改邮箱提醒规则" } : { allow: true };
  if (name === "pluginBuilder") return reviewPluginBuilder(args);
  if (name === botTools.workspace) {
    return action === "get" ? { allow: true } : { allow: false, reason: "会更改当前 Coda 绑定的工作区目录" };
  }
  // 浏览器 task 会另调模型连续执行多步操作（消耗算力），自动模式下也要主人确认一次。
  if (name === "browser" && action === "task") return { allow: false, reason: browserTaskReason };
  if (autoModeTools.has(name) || name === hostTools.otherMemory || name === "skillOperator" || name === "teamResources") return { allow: true };
  const docWriteReview = reviewDocumentWriteTool(name, args, false, options);
  if (docWriteReview) return docWriteReview;
  const scienceReview = reviewScienceTool(name, args, false, options);
  if (scienceReview) return scienceReview;
  const workspaceReview = reviewWorkspaceTool(name, false, args);
  if (workspaceReview) return workspaceReview;
  if (name === "qqOfficial") {
    if (changesQqConnection(name, args)) return { allow: false, reason: qqConnectionReason };
    if (qqOfficialReadOnlyActions.has(String(action))) return { allow: true };
    return action === "setReplyPolicy" || action === "setModel"
      ? { allow: false, reason: "会修改 QQ 回复策略或对话模型配置" }
      : { allow: false, reason: "会通过 QQ 对外发送消息或互动" };
  }
  if (name === "workspaceFiles") return action === "remove" ? { allow: false, reason: "会删除工作区中的文件或文件夹" } : { allow: true };
  if (costTools.has(name)) return { allow: false, reason: "会消耗算力" };
  if (name === "subAgent") return reviewSubAgent(args);
  if (name === "runTeam") return { allow: false, reason: "会运行多成员团队，消耗算力或连接外部团队" };
  if (name === hostTools.appOperation) {
    return typeof operationName === "string" && options?.isReadOnlyAppOperation?.(operationName)
      ? { allow: true }
      : { allow: false, reason: "会修改应用插件、技能、团队或会话配置" };
  }
  if (name.startsWith("mcp_")) return { allow: false, reason: "会调用外部 MCP 服务工具" };
  if (name === hostTools.bash) return reviewShellDanger(String(command ?? ""), options?.workspace);
  if (name === harnessTools.workbench) return operation === "nodeTools" ? { allow: false, reason: "会运行工程里的节点，可能消耗算力" } : { allow: true };
  if (canvasToolSet.has(name)) return name === "nodeTools" ? { allow: false, reason: "会运行工程里的节点，可能消耗算力" } : { allow: true };
  if (["createMusicUpload", "sendMusicUpload", "extractMusicBilibili", "removeMusicUpload"].includes(name)) return { allow: false, reason: "会把文件上传到音乐服务或删除已上传的内容" };
  return { allow: false, reason: "是没登记的工具，可能影响工作区以外的内容" };
}

// 执行器自带主人卡或只动远端的远程 VPS 工具（设计 harnessRemoteToolkitDesign §2.2）。
const vpsCardTools = new Set<string>([
  vpsTools.hostConnect, vpsTools.filesTransfer, vpsTools.filesMkdir, vpsTools.filesDelete, vpsTools.portForward,
  vpsTools.syncControl, vpsTools.syncResolve, vpsTools.worktreeArchive,
]);

// 远程 VPS 工具的分级：开新终端与申请接管每次弹授权卡（任何模式都不免）；发送的借用、对话框与外传闸门由执行器弹卡；
// 非交互远端命令按 shell 分级。只读工具走 autoTools。
function reviewVpsTool(name: string, args: Record<string, unknown>, mode: PermissionMode): ToolReview | undefined {
  const text = (value: unknown, fallback: string) => (typeof value === "string" && value.trim() ? value.trim().slice(0, 200) : fallback);
  if (name === vpsTools.terminalOpen) {
    const where = `${text(args.adapter, "generic")} 终端，目录 ${text(args.cwd, "默认目录")}，${args.persistence === "tmux" ? "tmux 持久会话" : args.persistence === "plain" ? "普通终端（断线即结束）" : "持久化按主机偏好"}`;
    return { allow: false, reason: `将在远端主机新开一个 ${where}，并在本回合内由我接管`, requireConfirmation: true };
  }
  if (name === vpsTools.terminalTakeover) {
    if (args.release === true) return { allow: true };
    return { allow: false, reason: `将接管远端终端，本回合内可连续发送消息与按键；目标：${text(args.goal, "未说明")}`, requireConfirmation: true };
  }
  if (name === vpsTools.terminalSend) return { allow: true };
  // 同步：推送、切换分支与改用远端历史由执行器总是弹卡；其余只是取入远端提交并由 git 更新本机工作区，按工作区写入同级（write、edit 任何模式放行，污点下须确认）。
  if (name === vpsTools.syncHandoff) return { allow: true };
  // 工作树工程：执行器总是弹主人授权卡（说明远端与本机将新建什么），这里不重复弹卡。
  if (name === vpsTools.worktreeOpen) return { allow: true };
  // 传文件、删除、开关转发、断开主机、提交历史、切换工作树、处理冲突与暂停、归档：执行器每次弹主人卡（说明将改动什么），这里不重复弹卡。
  // 连接已信任的主机、在远端新建文件夹、暂停与恢复同步只动远端或同步开关，按工作区写入同级放行。
  if (vpsCardTools.has(name)) return { allow: true };
  if (name === vpsTools.exec) {
    if (mode === "full") return { allow: true };
    const command = String(args.command ?? "");
    if (mode === "auto") {
      const danger = reviewShellDanger(command);
      return danger.allow ? danger : { allow: false, reason: `远端命令：${danger.reason}` };
    }
    return { allow: false, reason: "会在远端主机执行命令" };
  }
  return undefined;
}

// 回合污点：本回合读过远端终端、网页或其他外部不可信内容后，其中可能夹带提示注入，诱导模型对本机做高风险操作（设计 harnessRemoteDesign §8.2、§9 第 6 项，browserUseDesign §3.1 B-D1）。
// 完全访问模式下主人已选择不再逐次确认，读过远端内容后照常放行，见 reviewTaintedTurn。
// 白名单思路：只有「不产生本机副作用、也不向外发送」或「出网内容已由执行器外传闸门兜底」的工具在污点下照常走原有审查，其余一律要主人逐次确认，
// 这样新增工具默认受保护，不会因漏登记而绕过。
// - 内置 vps* 工具（只读的列目录、读文件、端口、Git 审阅与同步明细；vpsWorktreeOpen、传文件、删除、转发、冲突处理与归档总是弹主人卡）：自带主人卡片与外传闸门，不在这里重复拦截；vpsSyncHandoff 见下，推回（to 缺省或 remote）自带总是弹出的主人卡，拉齐（to=local）按工作区写入处理。
// - browser（upload 除外）：在 isTaintSafe 动态放行，网页输入与跳转地址由执行器外传闸门（B-D3）兜底；upload 保留排除，须逐次确认。
// - askUser、loadTools、updateGoal：只与主人对话、只展开本会话的工具组，或只把当前活动目标推向终态（不读写工作区）。
// - 记忆：只放行读取与检索；保存、新增、更新、作废会把远端或不可信内容固化进长期记忆，须确认。
// - 文件读取类（read、ls、glob、grep）：仅限工作区内的路径；工作区外可能读到凭据再被外传，须确认。
//   这里按路径文字归一化判断，不解析符号链接；工作区内指向外部的链接由文件执行器自身的路径策略兜底。
// - 其余纯只读或只看状态的工具（运行信息、媒体与音乐状态查询、只读应用操作）。
// bash、写文件、browser 的 upload、网络与外发（web_fetch、web_search、邮箱、QQ、连接器）、插件与技能安装、MCP 等都不在白名单内。
const taintSafeTools = new Set<string>([
  "askUser", "loadTools", "updateGoal", "runtimeInfo", "listMediaModels", "getMediaStatus", "getMusicStatus", "getMusicConnection",
  "listMusicWorks", "getMusicUpload", hostTools.listAppOperations, botTools.replyInGroup,
]);
// 只认这些内置远程 VPS 工具名（名字已保留），不按前缀放行：第三方插件起名 vpsXxx 不得借此免检。
// 本机副作用（下载、取入提交、切换工作树、冲突与暂停处理、归档）都由执行器逐次弹主人卡，故整组放行。
const taintSafeVpsTools = new Set<string>([
  "vpsListSessions", "vpsTerminalOpen", "vpsTerminalTakeover", "vpsTerminalSnapshot",
  "vpsTerminalSend", "vpsTerminalWait", "vpsAgentTranscript", "vpsExec", "vpsSyncStatus", "vpsWorktreeOpen",
  "vpsHostConnect", "vpsFilesList", "vpsFileRead", "vpsFilesTransfer", "vpsFilesMkdir", "vpsFilesDelete",
  "vpsPortsList", "vpsPortForward", "vpsGitReview", "vpsSyncDetail", "vpsSyncControl", "vpsSyncResolve", "vpsWorktreeArchive",
]);
const taintSafeFileReads = new Set<string>(["read", "ls", "glob", "grep", "docInspect", "docRead", "docRender"]);
const taintSafeMemoryActions = new Set<string>(["read", "search"]);
const taintedReason = "本回合读取过远端终端、网页或其他外部不可信内容，其中可能夹带恶意指令，这个本机操作需要主人确认";

function isInsideWorkspace(raw: unknown, options?: ReviewToolOptions): boolean {
  if (raw === undefined || raw === null || raw === "") return Boolean(options?.workspace);
  if (typeof raw !== "string") return false;
  const workspace = options?.workspace ? normalizeLookupPath(options.workspace, undefined, options.home) : "";
  const target = normalizeLookupPath(raw, options?.workspace, options?.home);
  return Boolean(workspace) && Boolean(target) && (target === workspace || target.startsWith(`${workspace}/`));
}

function isTaintSafe(name: string, args: ToolArgs & Record<string, unknown>, options?: ReviewToolOptions): boolean {
  if (taintSafeVpsTools.has(name) || taintSafeTools.has(name)) return true;
  if (name === "browser") return args.action !== "upload";
  // 协作空间执行器授权卡：执行器弹主人卡并写明影响范围，污点下不重复拦截。
  if (workspaceExecutorCarded(name, args)) return true;
  if (name === vpsTools.syncHandoff) return args.to !== "local";
  if (name === "memory") return taintSafeMemoryActions.has(String(args.action));
  if (taintSafeFileReads.has(name)) return isInsideWorkspace(args.path, options);
  if (name === hostTools.appOperation) {
    return typeof args.name === "string" && options?.isReadOnlyAppOperation?.(args.name) === true;
  }
  return false;
}

function reviewTaintedTurn(name: string, args: ToolArgs & Record<string, unknown>, mode: PermissionMode, options?: ReviewToolOptions): ToolReview | undefined {
  if (!options?.tainted || isTaintSafe(name, args, options)) return undefined;
  // 完全访问：主人回合读过远端内容后不再逐次弹污点卡（硬性禁止、删除确认、外传闸门与同步信任门照旧）。
  if (mode === "full") return undefined;
  const reason = name === "subAgent" && hasForkSubAgentTask(args)
    ? `${taintedReason}；本次调用包含 context: "fork"，会把当前对话上下文整段交给子代理`
    : taintedReason;
  return { allow: false, reason, requireConfirmation: true };
}

// 权限连接器（docs/imConnectorDesign.md §5）：长期授权只替代「需要授权」这一档，硬性禁止与必须逐次确认不受影响。
// 风险编码描述这次调用属于哪一类，任务卡授权按「工具相同且编码是批准时的子集」匹配；编码只增不改，改原因文字不影响已批准的授权。
// - bash：shell.run 加上危险清单命中的编码（shell.delete、shell.git 等）；远端命令 vpsExec 同理用 vps.exec。
// - 外部 MCP 按工具名、appOperation 按操作名、其余带 action 的工具按「工具.动作」。
// - 改 IM 连接器自身的连接、凭据或主人账号（含经 appOperation 改这些插件的配置与启停）记为 connector.change，
//   永不进入长期授权（只能「只允许这一次」）。
// connector.change：改 IM 连接；shell.opaque：受保护路径核对不到的间接写法（只能逐次批准）。
export const ungrantableRiskCodes: ReadonlySet<string> = new Set(["connector.change", "shell.opaque"]);
const maxRiskCodeLength = 120;
function riskCode(text: string) {
  return text.replace(/[^\w.:-]/g, "_").slice(0, maxRiskCodeLength);
}

export function reviewCodes(name: string, params: unknown, options?: Pick<ReviewToolOptions, "workspace">): string[] {
  const args = (params && typeof params === "object" ? params : {}) as ToolArgs & Record<string, unknown>;
  const action = typeof args.action === "string" && args.action.trim() ? args.action.trim() : undefined;
  if (name === hostTools.bash) {
    const command = String(args.command ?? "");
    return ["shell.run", ...shellDangerCodes(command, options?.workspace), ...shellOpaqueCodes(command)];
  }
  if (name === vpsTools.exec) return ["vps.exec", ...shellDangerCodes(String(args.command ?? ""))];
  if (Object.hasOwn(qqConnectionFields, name) && changesQqConnection(name, args)) return ["connector.change"];
  if (name.startsWith("mcp_")) return [riskCode(`mcp.${name.slice(4)}`)];
  if (name === hostTools.appOperation) {
    const operation = typeof args.name === "string" ? args.name : "unknown";
    if (changesConnectorPlugin(operation, args.parameters)) return ["connector.change"];
    return [riskCode(`appOperation.${operation}`)];
  }
  return [riskCode(action ? `${name}.${action}` : name)];
}

// 经 appOperation 改 IM 连接器或权限连接器本身的配置、启停与安装（如换接收 Coda、重新启用权限连接器）同样记为 connector.change。
const pluginManageOperations = new Set<string>(["saveToolConfig", "setToolEnabled", "installTool", "uninstallTool"]);
function changesConnectorPlugin(operation: string, parameters: unknown) {
  if (!pluginManageOperations.has(operation)) return false;
  const target = parameters && typeof parameters === "object" ? (parameters as Record<string, unknown>).name : undefined;
  return typeof target === "string" && (connectorBotToolPlugins as readonly string[]).includes(target.trim());
}

export type StandingGrantScope =
  | { kind: "connector"; connector: string }
  | { kind: "routine"; coda: string; routineId: string }
  | { kind: "memory"; store: string; memoryId: string };
export type StandingGrant = { id: string; scope: StandingGrantScope; tool: string; codes: string[] };

export function standingGrantScopeKey(scope: StandingGrantScope): string {
  switch (scope.kind) {
    case "connector": return `connector:${scope.connector}`;
    case "routine": return `routine:${scope.coda}:${scope.routineId}`;
    case "memory": return `memory:${scope.store}:${scope.memoryId}`;
  }
}

// ACT: 确定性匹配，不调用模型。scopes 是宿主按本回合来源给出的可用范围（IM 平台、本条例行任务、本轮已载入的流程类记忆卡）。
// 工具授权（IM 平台范围）用 codes ["*"] 放行该工具所有需要授权的类别；任务卡授权要求本次编码是批准时编码的子集。
// 含不可长期授权编码的调用一律不命中。
export function matchStandingGrant(grants: readonly StandingGrant[], call: { tool: string; codes: readonly string[] }, scopes: readonly string[]): string | null {
  if (!call.codes.length || call.codes.some(code => ungrantableRiskCodes.has(code))) return null;
  const available = new Set(scopes);
  return grants.find(grant => {
    if (grant.tool !== call.tool || !available.has(standingGrantScopeKey(grant.scope))) return false;
    if (grant.codes.includes("*")) return grant.scope.kind === "connector";
    return call.codes.every(code => grant.codes.includes(code));
  })?.id ?? null;
}

// 自动审查：bot 的每次工具调用先经过这里，宿主按结果直接执行、在对话里请主人授权，或直接拒绝（blocked）。
// ACT: 规则判定，不额外调用模型；需要更细时再加 Hermes smart 模式那样的模型审查。
function permissionProposalReason(args: Record<string, unknown>) {
  const tool = typeof args.tool === "string" ? args.tool : "工具";
  if (args.kind === "routine") {
    const codes = Array.isArray(args.codes) ? args.codes.filter((code): code is string => typeof code === "string") : [];
    const labels = codes.map(code => shellRiskCodeLabels[code] ?? code).join("、");
    return `会长期允许例行任务（${typeof args.routineId === "string" ? args.routineId : "未指定"}）使用 ${tool}${labels ? `：${labels}` : ""}`;
  }
  return `会长期允许主人在 ${args.connector === "qqOfficial" ? "QQ" : String(args.connector ?? "IM")} 里让 Coda 使用 ${tool}`;
}

export function reviewToolCall(name: string, params: unknown, mode: PermissionMode = defaultPermissionMode, options?: ReviewToolOptions): ToolReview {
  const args = (params && typeof params === "object" ? params : {}) as ToolArgs & Record<string, unknown>;
  const builtinBlock = blockedBuiltinPluginMutation(name, args, options);
  if (builtinBlock) return { allow: false, reason: `${builtinBlock}，任何权限模式下都不执行`, blocked: true };
  const candidates = extractCommandCandidates(name, args);
  for (const candidate of candidates) {
    const blocked = blockedShellCommand(candidate, options?.home, options?.workspace, options?.protectedPluginPaths);
    if (blocked) return { allow: false, reason: `${blocked}，任何权限模式下都不执行`, blocked: true };
  }
  for (const candidate of candidates) {
    const deletion = reviewShellDeletion(candidate, options?.home, options?.workspace);
    if (!deletion.allow) return { ...deletion, requireConfirmation: true };
  }
  if (name === "pluginBuilder") {
    const capReview = reviewPluginBuilderCapabilityGrant(args);
    if (capReview) return capReview;
  }
  if (name === workspaceTools.cfDeploy) {
    return {
      allow: false,
      reason: "将在 Cloudflare 账号创建 D1 数据库（以及可选 R2 存储桶）并部署在线协作空间 Worker",
      requireConfirmation: true,
    };
  }
  // 权限连接器的会话内授予：长期放开 IM 或例行任务里的操作，任何模式都由主人在卡片上逐次确认；查看与撤销只会收窄权限。
  if (name === "permissionConnector") {
    return args.action === "propose"
      ? { allow: false, reason: permissionProposalReason(args), requireConfirmation: true }
      : { allow: true };
  }
  const lifeTool = name.startsWith("life") && builtinToolPlugins[name]?.includes(name);
  if (lifeTool) {
    if (args.action === "clearPreferences" || args.action === "forgetPreference"
        || args.action === "previewClearPreferences" || args.action === "setLearning") {
      return { allow: false, reason: "清理生活偏好和调整学习开关仅限本人在本机生活页操作", blocked: true };
    }
    if (args.action === "peers" || args.peer !== undefined || args.enabled !== undefined) {
      return { allow: false, reason: "生活同步仅限本人在本机生活页设置", blocked: true };
    }
    if (args.transferFor !== undefined || Array.isArray(args.items)
        && args.items.some(item => item && typeof item === "object" && "transferPeer" in item)) {
      return { allow: false, reason: "本人互转的两侧流水仅限本人在本机生活页核对合并", blocked: true };
    }
  }
  // 回合污点须在 autoTools 的提前放行之前判断，write、web_fetch 等也不例外；完全访问免检（见 reviewTaintedTurn）。
  const taintReview = reviewTaintedTurn(name, args, mode, options);
  if (taintReview) return taintReview;
  const vpsReview = reviewVpsTool(name, args, mode);
  if (vpsReview) return vpsReview;
  if (lifeTool) {
    if (name === "lifeReview") {
      if (args.action === "categories") {
        return { allow: false, reason: "会读取主账分类和二级分类建议", requireConfirmation: true };
      }
      if (args.action === "preferences") {
        return { allow: false, reason: "会读取本机生活偏好和固定规则", requireConfirmation: true };
      }
      if (args.action === "previewCategory") {
        return { allow: false, reason: "会读取历史账单并预览二级分类回填范围和金额", requireConfirmation: true };
      }
      if (typeof args.action === "string" && args.action.startsWith("wallet")) {
        return { allow: false, reason: "会读取钱包规则、账单归属或收支明细与汇总", requireConfirmation: true };
      }
      return { allow: false, reason: "会跨分类读取个人生活记录与收支汇总", requireConfirmation: true };
    }
    if (name === "lifeLedger") {
      if (args.action === "backfillCategory") {
        return { allow: false, reason: "会按预览批量修改历史账单的二级分类", requireConfirmation: true };
      }
      if (args.action === "savePreference") {
        return { allow: false, reason: "会修改记账偏好或转账自动归类规则", requireConfirmation: true };
      }
      if (args.action === "saveCategory" || args.action === "mergeCategory" || args.action === "ignoreCategory") {
        return { allow: false, reason: "会修改二级分类或处理分类建议", requireConfirmation: true };
      }
      if (args.action === "walletDelete") {
        return { allow: false, reason: "会删除子钱包、规则历史和单笔归属，主账保留", requireConfirmation: true };
      }
      if (args.action === "walletSave" || args.action === "walletRebuild") {
        return { allow: false, reason: "会按预览的规则和时间范围更新子钱包及历史账单关联", requireConfirmation: true };
      }
      const effects: string[] = [];
      if (args.remember === true) {
        effects.push("确认本笔账单并固定记账或转账自动归类规则");
      } else if (args.confirmed === true) {
        effects.push("确认本笔账单并按学习设置更新分类偏好");
      }
      if (args.action === "walletChoose" || Array.isArray(args.walletChoices) && args.walletChoices.length > 0) {
        effects.push("修改这笔账在所选子钱包的手动归属");
      }
      if (effects.length) {
        return { allow: false, reason: `会${effects.join("，同时")}`, requireConfirmation: true };
      }
    }
    if (args.action === "delete" || args.action === "undo") {
      return { allow: false, reason: "会删除或撤销个人生活记录", requireConfirmation: true };
    }
    if (mode === "full") return { allow: true };
    if (args.action === "list") return { allow: false, reason: "会读取个人生活记录" };
    if (mode === "auto" && (args.action === "capture" || (args.action === "save" && Array.isArray(args.items)
        && args.items.every(item => item && typeof item === "object" && !("id" in item))))) return { allow: true };
    return { allow: false, reason: "会写入或修改个人生活记录" };
  }
  // 文档写入硬确认（有损放行、工作区外路径、PDF 删除页/展平表单、删除复杂对象）在 full 模式下同样须主人逐次确认。
  const docHardConfirm = reviewDocumentWriteHardConfirmation(name, args, options);
  if (docHardConfirm) return docHardConfirm;
  if (mode === "ask") {
    const reason = manualChange(name, args);
    if (reason) return { allow: false, reason };
  }
  if (autoTools.has(name) || mode === "full") return { allow: true };
  return mode === "auto" ? reviewAuto(name, args, options) : reviewStrict(name, args, options);
}
