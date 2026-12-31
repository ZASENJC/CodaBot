import { z } from "zod";

// C4 的 client.channel 管理原生请求去向。会话内部权限还要按已验签的具体操作判定。
// `kernel` 里只看不改的几项（目标、回合、任务列表与输出）不必持有控制，由接力后端按具体操作放行。
export const relayActions = {
  projects: "observe", kernels: "observe", list: "observe", sessions: "observe", snapshot: "observe", events: "observe",
  gitStatus: "observe", gitDiff: "observe", gitBranches: "observe", files: "observe", permission: "observe", subagent: "observe", commands: "observe", hosts: "observe", terminals: "observe", history: "observe", conversation: "observe", detail: "observe", file: "observe",
  create: "device", discard: "device", connect: "device", open: "device", take: "device",
  rename: "device", archive: "device", remove: "device", fork: "device", login: "device",
  gitStage: "device", gitUnstage: "device", gitDiscard: "device", gitCommit: "device", gitCheckout: "device", setPermission: "device", quota: "device",
  heartbeat: "holder", release: "holder", prompt: "holder", cancel: "holder", model: "holder", config: "holder",
  answer: "holder", elicit: "holder", rewind: "holder", input: "holder", resize: "holder", codex: "holder", kernel: "holder",
} as const;
export type HarnessRelayAction = keyof typeof relayActions;

const clientModule = z.strictObject({
  id: z.string(), installed: z.boolean(), enabled: z.boolean(),
}).meta({ id: "ClientModule" });
const clientCapabilities = z.strictObject({
  modules: z.array(clientModule), nativeRelay: z.boolean(),
  // Harness 接力协议版本：2 起支持工程会话一览、新建预建与通用配置（docs/harnessRelayDirectDesign.md）；
  // 3 起 Science 单聊由电脑上的外部内核执行，手机须先获准并逐次签名（docs/externalKernelDesign.md §7）。
  harnessRelay: z.int().optional(),
}).meta({ id: "ClientCapabilities" });
const relayPair = z.strictObject({
  status: z.string(), code: z.string().optional(), ticket: z.string().optional(),
  // 手机本机宿主返回：校验码由本机推导，还要本人在手机上确认一致。没有此项的校验码来自旧版电脑。
  compare: z.boolean().optional(),
}).meta({ id: "RelayPair" });
const workspaceTodoChange = z.strictObject({
  workspaceId: z.string(), id: z.string().optional(), expectedRevision: z.int().optional(),
  spaceId: z.string().optional(), title: z.string().optional(), bodyMd: z.string().optional(), status: z.string().optional(),
}).meta({ id: "WorkspaceTodoChange" });
const clientSession = z.strictObject({
  directory: z.string(), sessionFile: z.string(),
}).meta({ id: "ClientSession" });
const clientLease = z.strictObject({
  directory: z.string(), clientId: z.string(), force: z.boolean().optional(),
}).meta({ id: "ClientLease" });
const clientReadState = z.strictObject({
  read: z.boolean().optional(), bookmarked: z.boolean().optional(), readLater: z.boolean().optional(),
  dismissed: z.boolean().optional(), userNote: z.string().nullable().optional(),
}).meta({ id: "ClientReadState" });
const clientModel = z.object({
  modelId: z.string(), label: z.string(), providerLabel: z.string(), customProviderId: z.string().optional(),
  group: z.string().optional(), isPrimary: z.boolean().optional(), upstreamModelId: z.string().optional(),
  reasoningLevels: z.array(z.string()).optional(), toolCalls: z.boolean().optional(),
}).meta({ id: "ClientModel" });

const clientLoginProgress = z.object({
  state: z.string(), completing: z.boolean().optional(), message: z.string().optional(),
}).meta({ id: "ClientLoginProgress" });

const clientBotRevision = z.strictObject({
  file: z.string(), revision: z.string(),
}).meta({ id: "ClientBotRevision" });

const lifeCloudSettings = z.strictObject({
  provider: z.string().refine(value => ["off", "icloud", "direct"].includes(value)),
  preferences: z.boolean(), wallets: z.boolean(), entries: z.boolean(), attachments: z.boolean(),
}).meta({ id: "LifeCloudSettings" });

// UIKit 只提交本机附加范围的摘要。账号、设备、宿主版本与一次性授权均由手机宿主管理。
const clientClearRequest = z.strictObject({
  action: z.string(), ticket: z.string().optional(), nativeStamp: z.string().optional(),
}).meta({ id: "ClientClearRequest" });
const clientClearScope = z.strictObject({
  account: z.string(), device: z.string(), primary: z.string().optional(), lifeSync: z.boolean(),
  // 仅列本机会话的已保存授权。未确认上传量按授权内的同步对象计，缺失表示未知。
  cloudSettings: lifeCloudSettings.optional(), unsyncedCloudItems: z.int().optional(),
  roles: z.int(), sessions: z.int(), chatAttachments: z.int(), privateStores: z.int(), privateMemories: z.int(),
  bindings: z.int(), cursors: z.int(),
  records: z.int().optional(), ledgerRecords: z.int().optional(), attachments: z.int().optional(),
  unsyncedRecords: z.int().optional(), categories: z.int().optional(), preferences: z.int().optional(),
  feedback: z.int().optional(), undoRecords: z.int().optional(),
  wallets: z.int().optional(), walletVersions: z.int().optional(), walletLinks: z.int().optional(),
}).meta({ id: "ClientClearScope" });
const clientClearResult = z.strictObject({
  ticket: z.string().optional(), scope: clientClearScope.optional(),
  completed: z.array(z.string()), pending: z.array(z.string()),
}).meta({ id: "ClientClearResult" });

const clientBotSync = z.strictObject({
  changed: z.int(), pending: z.int(), total: z.int(), conflicts: z.int(),
  changedKeys: z.array(z.string()), pendingKeys: z.array(z.string()), missingAttachments: z.int().optional(),
}).meta({ id: "ClientBotSync" });
const acpRegistryEntry = z.strictObject({
  kernel: z.string(), label: z.string(), source: z.string(),
  program: z.string(), args: z.array(z.string()), version: z.string(), revision: z.string(),
}).meta({ id: "AcpRegistryEntry" });
const acpRegistry = z.strictObject({
  kernels: z.array(acpRegistryEntry),
}).meta({ id: "AcpRegistry" });
const acpCandidates = z.strictObject({
  candidates: z.array(acpRegistryEntry), manifest: z.string(),
}).meta({ id: "AcpCandidates" });
const acpRegistryChange = z.strictObject({
  action: z.string(), kernel: z.string(), revision: z.string(), previous: z.string().optional(),
}).meta({ id: "AcpRegistryChange" });
const clientKernelAccess = z.strictObject({
  kernel: z.string(), detected: z.boolean(), remembered: z.boolean(), devices: z.int(), revision: z.string(),
}).meta({ id: "ClientKernelAccess" });
const clientKernelQuery = z.strictObject({
  sessionFile: z.string(), localKernel: z.string(), kernelModel: z.string().optional(),
}).meta({ id: "ClientKernelQuery" });
const clientKernelChoice = z.strictObject({
  key: z.string(), name: z.string(), image: z.boolean().optional(), audio: z.boolean().optional(),
}).meta({ id: "ClientKernelChoice" });
const clientKernelModel = clientKernelChoice.extend({
  levels: z.array(clientKernelChoice).optional(),
}).meta({ id: "ClientKernelModel" });
const clientPermissionRule = z.strictObject({
  kind: z.string(), key: z.string(), value: z.string(),
}).meta({ id: "ClientPermissionRule" });
const clientPermissionEvent = z.strictObject({
  time: z.string(), source: z.string(), tool: z.string(), result: z.string(), basis: z.string(),
}).meta({ id: "ClientPermissionEvent" });
const clientPermissions = z.strictObject({
  rules: z.array(clientPermissionRule), history: z.array(clientPermissionEvent),
}).meta({ id: "ClientPermissions" });
const clientToolPermission = z.strictObject({
  full: z.boolean(), nativeMode: z.string().optional(),
}).meta({ id: "ClientToolPermission" });
const clientKernelCatalog = z.strictObject({
  modes: z.array(clientKernelChoice).optional(), mode: z.string().optional(),
  kernel: z.string(), models: z.array(clientKernelModel), efforts: z.array(clientKernelChoice),
  model: z.string().optional(), effort: z.string().optional(),
}).meta({ id: "ClientKernelCatalog" });

const providerProbe = z.strictObject({
  baseUrl: z.string(), protocol: z.string(), id: z.string().optional(), apiKey: z.string().optional(),
  clearApiKey: z.boolean().optional(), modelId: z.string().optional(), modelType: z.string().optional(),
}).meta({ id: "ProviderProbe" });
const providerTestResult = z.strictObject({
  ok: z.boolean(), latencyMs: z.int(), mode: z.string(), detail: z.string(),
}).meta({ id: "ProviderTestResult" });
const clientReleaseNotes = z.strictObject({
  version: z.string(), content: z.string(),
}).meta({ id: "ClientReleaseNotes" });

const harnessDevice = z.strictObject({
  name: z.string(), key: z.string(),
  // 两端互相核对过公钥，可以加密同步生活数据。只用于 Bot 设备。
  verified: z.boolean().optional(),
}).meta({ id: "HarnessDevice" });
const harnessPairRequest = z.strictObject({
  name: z.string(), id: z.string(), code: z.string(),
  // 已批准的设备重新核对公钥，不是新设备。
  known: z.boolean().optional(),
  // 校验码由双方公钥推导，手机上也要比较并确认。
  compare: z.boolean().optional(),
}).meta({ id: "HarnessPairRequest" });
const harnessHandback = z.strictObject({
  title: z.string(), key: z.string(), epoch: z.string(),
}).meta({ id: "HarnessHandback" });
const harnessRelayState = z.strictObject({
  devices: z.array(harnessDevice), pending: z.array(harnessPairRequest), controls: z.array(harnessHandback),
}).meta({ id: "HarnessRelayState" });
const harnessPairInput = z.strictObject({
  name: z.string(),
}).meta({ id: "HarnessPairInput" });
const harnessTerminalInput = z.strictObject({
  inputSeq: z.int(), origin: z.string(), encoding: z.string(), data: z.string(),
}).meta({ id: "HarnessTerminalInput" });
const harnessTerminalSize = z.strictObject({
  cols: z.int(), rows: z.int(),
}).meta({ id: "HarnessTerminalSize" });
const harnessSessionAddress = z.strictObject({
  vendor: z.string(), directory: z.string(), sessionId: z.string(),
}).meta({ id: "HarnessSessionAddress" });
const workspaceDocumentSave = z.strictObject({
  workspaceId: z.string(), docId: z.string(), expectedRevision: z.int(), contentMd: z.string().optional(),
}).meta({ id: "WorkspaceDocumentSave" });
const scienceSeat = z.strictObject({
  seatId: z.string(), roleName: z.string(), modelId: z.string(), thinkingLevel: z.string().optional(),
}).meta({ id: "ScienceSeat" });
const newsCompanion = z.strictObject({
  modelId: z.string(), kind: z.string(), tone: z.string(),
}).meta({ id: "NewsCompanion" });

const lifeAsset = z.strictObject({
  digest: z.string(), name: z.string(), mime: z.string(), size: z.int(),
}).meta({ id: "LifeAsset" });
const lifePeer = z.strictObject({
  id: z.string(), name: z.string(), enabled: z.boolean(),
  // 互相核对过公钥后 verified 为真，此前不同步。code 是手机上等本人比较的校验码，waiting 表示手机已确认、还在等电脑。
  verified: z.boolean().optional(), code: z.string().optional(), waiting: z.boolean().optional(),
  // 本机有对端还不知道的变化时 pending 为真。conflicts 是待本人选择的规则冲突数，note 是需要处理的情况。
  pending: z.boolean().optional(), lastSync: z.int().optional(),
  conflicts: z.int().optional(), note: z.string().optional(),
}).meta({ id: "LifePeer" });
const cloudCategory = z.string().refine(value => ["preferences", "wallets", "entries", "attachments"].includes(value));
const lifeCloudScope = z.strictObject({
  scope: cloudCategory,
  localCount: z.int(), remoteCount: z.int(), bytes: z.int(), details: z.array(z.string()),
}).meta({ id: "LifeCloudScope" });
const lifeCloudVersion = z.strictObject({
  summary: z.string(), deleted: z.boolean(),
}).meta({ id: "LifeCloudVersion" });
const lifeCloudConflict = z.strictObject({
  scope: cloudCategory, reference: z.string(), token: z.string(),
  local: lifeCloudVersion, remote: lifeCloudVersion,
}).meta({ id: "LifeCloudConflict" });
const lifeCloudConflictPage = z.strictObject({
  offset: z.int(), pageSize: z.int(), items: z.array(lifeCloudConflict),
}).meta({ id: "LifeCloudConflictPage" });
const lifeCloudStatus = z.strictObject({
  settings: lifeCloudSettings, icloudVisible: z.boolean(), icloudAvailable: z.boolean(),
  account: z.string().optional(), scopes: z.array(lifeCloudScope), lastSync: z.int().optional(),
  warning: z.string().optional(), conflicts: z.int(), conflictPage: lifeCloudConflictPage.optional(),
}).meta({ id: "LifeCloudStatus" });
const lifeUpload = z.strictObject({
  name: z.string(), content: z.string(),
}).meta({ id: "LifeUpload" });
// 本人互转以转出账为主账。转入侧原文及附件来源由宿主按原修订补全。
const lifeTransferPeer = z.strictObject({
  id: z.string(), revision: z.string(), title: z.string(), at: z.int(), cents: z.int(),
  account: z.string(), channel: z.string(), transactionId: z.string(), source: z.string().optional(),
  body: z.string().optional(), tags: z.array(z.string()).optional(), group: z.string().optional(),
  merchant: z.string().optional(), counterparty: z.string().optional(), purpose: z.string().optional(),
  assetDigest: z.string().optional(),
  imageDigest: z.string().optional(), receiptPage: z.string().optional(), receiptIssue: z.string().optional(),
}).meta({ id: "LifeTransferPeer" });
const lifeWalletCondition = z.strictObject({
  field: z.string(), op: z.string(), value: z.string().optional(),
  min: z.int().optional(), max: z.int().optional(),
}).meta({ id: "LifeWalletCondition" });
const lifeWalletGroup = z.strictObject({
  mode: z.string(), conditions: z.array(lifeWalletCondition),
}).meta({ id: "LifeWalletGroup" });
const lifeWallet = z.strictObject({
  id: z.string().optional(), revision: z.string().optional(),
  name: z.string(), enabled: z.boolean(), scope: z.string(),
  start: z.int().optional(), timeZone: z.string().optional(),
  mode: z.string(), include: z.array(lifeWalletGroup), exclude: z.array(lifeWalletGroup).optional(),
  updatedAt: z.int().optional(),
}).meta({ id: "LifeWallet" });
const lifeWalletChoice = z.strictObject({
  walletId: z.string(), revision: z.string(), choice: z.string(),
}).meta({ id: "LifeWalletChoice" });
const lifeWalletMatch = z.strictObject({
  ...lifeWalletChoice.shape, included: z.boolean(), reason: z.string(),
}).meta({ id: "LifeWalletMatch" });
const lifeWalletSummary = z.strictObject({
  net: z.int(), firstAt: z.int().optional(), lastAt: z.int().optional(),
  added: z.int().optional(), removed: z.int().optional(),
}).meta({ id: "LifeWalletSummary" });
// Vision 的位置以左上角为原点，坐标、尺寸和置信度均以万分比传递。
const lifeReceiptCandidate = z.strictObject({
  text: z.string(), confidence: z.int(),
}).meta({ id: "LifeReceiptCandidate" });
const lifeReceiptLine = z.strictObject({
  x: z.int(), y: z.int(), width: z.int(), height: z.int(),
  candidates: z.array(lifeReceiptCandidate),
}).meta({ id: "LifeReceiptLine" });
const lifeReceipt = z.strictObject({
  digest: z.string(), lines: z.array(lifeReceiptLine),
}).meta({ id: "LifeReceipt" });
const lifeReceiptTarget = z.strictObject({
  id: z.string(), revision: z.string(), undoId: z.string().optional(),
}).meta({ id: "LifeReceiptTarget" });
const lifeReceiptSettings = z.strictObject({
  automatic: z.boolean(), hideAmount: z.boolean(), keepImage: z.boolean(),
}).meta({ id: "LifeReceiptSettings" });
const lifeEntry = z.strictObject({
  kind: z.string(), title: z.string(), at: z.int(),
  anchor: z.int().optional(),
  id: z.string().optional(), revision: z.string().optional(), source: z.string().optional(),
  body: z.string().optional(), tags: z.array(z.string()).optional(), pinned: z.boolean().optional(),
  cents: z.int().optional(), category: z.string().optional(), account: z.string().optional(),
  subcategory: z.string().optional(), categoryId: z.string().optional(),
  merchant: z.string().optional(), counterparty: z.string().optional(),
  direction: z.string().optional(), purpose: z.string().optional(),
  transactionId: z.string().optional(), channel: z.string().optional(), pending: z.boolean().optional(),
  transferPeer: lifeTransferPeer.optional(),
  refundOf: z.string().optional(),
  destination: z.string().optional(), cycle: z.string().optional(), until: z.int().optional(),
  alert: z.int().optional(), done: z.boolean().optional(), group: z.string().optional(),
  asset: lifeAsset.optional(),
  imageDigest: z.string().optional(), receiptPage: z.string().optional(), receiptIssue: z.string().optional(),
  target: z.string().optional(), link: z.string().optional(),
  conflict: z.boolean().optional(),
  address: z.string().optional(), latitude: z.int().optional(), longitude: z.int().optional(),
  accuracy: z.int().optional(), code: z.string().optional(),
}).meta({ id: "LifeEntry" });
const lifeCategory = z.strictObject({
  id: z.string(), kind: z.string(), name: z.string(), parentId: z.string().optional(),
  hidden: z.boolean().optional(), sort: z.int().optional(),
}).meta({ id: "LifeCategory" });
const lifeCategoryChange = z.strictObject({
  parentId: z.string(), name: z.string(), id: z.string().optional(), purpose: z.string().optional(),
  hidden: z.boolean().optional(), sort: z.int().optional(),
}).meta({ id: "LifeCategoryChange" });
const lifeCategorySuggestion = z.strictObject({
  parentId: z.string(), name: z.string(), count: z.int(), cents: z.int(), start: z.int(), end: z.int(),
}).meta({ id: "LifeCategorySuggestion" });
const lifeCategoryPreview = z.strictObject({
  count: z.int(), cents: z.int(), start: z.int(), end: z.int(), token: z.string(),
}).meta({ id: "LifeCategoryPreview" });
const lifePreference = z.strictObject({
  id: z.string().optional(), domain: z.string(), subject: z.string(), scene: z.string(),
  direction: z.string().optional(), categoryId: z.string().optional(), value: z.string().optional(),
  fixed: z.boolean().optional(), count: z.int().optional(), lastUsed: z.int().optional(),
}).meta({ id: "LifePreference" });
const lifePreferencePreview = z.strictObject({
  token: z.string(), learned: z.int(), fixed: z.int(), feedback: z.int(), undoFeedback: z.int(), suggestions: z.int(),
}).meta({ id: "LifePreferencePreview" });
const lifeCommand = z.strictObject({
  format: z.string().optional(),
  action: z.string(), items: z.array(lifeEntry).optional(), requestId: z.string().optional(),
  text: z.string().optional(), kind: z.string().optional(), query: z.string().optional(),
  start: z.int().optional(), end: z.int().optional(), offset: z.int().optional(), limit: z.int().optional(),
  upload: lifeUpload.optional(), origin: z.string().optional(),
  peer: z.string().optional(), enabled: z.boolean().optional(),
  pages: z.array(lifeUpload).optional(),
  pending: z.boolean().optional(),
  // 列表按完成状态筛选。备忘、扫描件等没有「完成」一说的分类以此表示归档。
  done: z.boolean().optional(),
  categoryChange: lifeCategoryChange.optional(), preference: lifePreference.optional(),
  transferFor: z.string().optional(),
  domain: z.string().optional(), confirmed: z.boolean().optional(), remember: z.boolean().optional(),
  confirmedRows: z.array(z.int()).optional(),
  wallet: lifeWallet.optional(), walletIds: z.array(z.string()).optional(),
  walletChoices: z.array(lifeWalletChoice).optional(), walletToken: z.string().optional(),
  walletRemoved: z.boolean().optional(),
  receipt: lifeReceipt.optional(), receiptSettings: lifeReceiptSettings.optional(),
  // cloudStatus 带 offset 时才取冲突页，带 peer 时查设备直连。cloudResolve 回传该页位置、单项凭据和本人选择。
  cloudSettings: lifeCloudSettings.optional(), cloudToken: z.string().optional(),
  cloudChoice: z.string().refine(value => value === "local" || value === "remote").optional(),
}).meta({ id: "LifeCommand" });
const lifeBucket = z.strictObject({
  label: z.string(), cents: z.int(), count: z.int(), start: z.int().optional(),
}).meta({ id: "LifeBucket" });
const lifeOverview = z.strictObject({
  day: z.int(), income: z.int(), expense: z.int(), pending: z.int(), count: z.int(),
}).meta({ id: "LifeOverview" });
const lifeReport = z.strictObject({
  overview: lifeOverview, monthlyIncome: z.int(), monthlyExpense: z.int(), budget: z.int(),
  recurring: z.int(), categories: z.array(lifeBucket), months: z.array(lifeBucket),
}).meta({ id: "LifeReport" });
const lifeResult = z.strictObject({
  pendingCount: z.int(), pendingCents: z.int(),
  categories: z.array(lifeCategory).optional(), categorySuggestions: z.array(lifeCategorySuggestion).optional(),
  categoryPreview: lifeCategoryPreview.optional(), preferences: z.array(lifePreference).optional(),
  preferencePreview: lifePreferencePreview.optional(), learningEnabled: z.boolean().optional(),
  receiptSettings: lifeReceiptSettings.optional(),
  report: lifeReport.optional(),
  cloudStatus: lifeCloudStatus.optional(), cloudToken: z.string().optional(),
  file: z.string().optional(),
  peers: z.array(lifePeer).optional(),
  items: z.array(lifeEntry), total: z.int(), income: z.int(), expense: z.int(), budget: z.int(),
  undoId: z.string().optional(), conflicts: z.array(z.string()), stamp: z.string(),
  wallets: z.array(lifeWallet).optional(), walletMatches: z.array(lifeWalletMatch).optional(),
  walletSummary: lifeWalletSummary.optional(), walletToken: z.string().optional(),
}).meta({ id: "LifeResult" });
export type LifeWalletCondition = z.infer<typeof lifeWalletCondition>;
export type LifeWalletGroup = z.infer<typeof lifeWalletGroup>;
export type LifeWallet = z.infer<typeof lifeWallet>;
export type LifeWalletChoice = z.infer<typeof lifeWalletChoice>;
export type LifeWalletMatch = z.infer<typeof lifeWalletMatch>;
export type LifeWalletSummary = z.infer<typeof lifeWalletSummary>;
export type LifeEntry = z.infer<typeof lifeEntry>;
export type LifeTransferPeer = z.infer<typeof lifeTransferPeer>;
export type LifeCategory = z.infer<typeof lifeCategory>;
export type LifeCategoryChange = z.infer<typeof lifeCategoryChange>;
export type LifeCategorySuggestion = z.infer<typeof lifeCategorySuggestion>;
export type LifeCategoryPreview = z.infer<typeof lifeCategoryPreview>;
export type LifePreference = z.infer<typeof lifePreference>;
export type LifePreferencePreview = z.infer<typeof lifePreferencePreview>;
export type LifeReport = z.infer<typeof lifeReport>;
export type LifeBucket = z.infer<typeof lifeBucket>;
export type LifeOverview = z.infer<typeof lifeOverview>;
export type LifePeer = z.infer<typeof lifePeer>;
export type LifeCloudSettings = z.infer<typeof lifeCloudSettings>;
export type LifeCloudScope = z.infer<typeof lifeCloudScope>;
export type LifeCloudVersion = z.infer<typeof lifeCloudVersion>;
export type LifeCloudConflict = z.infer<typeof lifeCloudConflict>;
export type LifeCloudConflictPage = z.infer<typeof lifeCloudConflictPage>;
export type LifeCloudStatus = z.infer<typeof lifeCloudStatus>;
export type LifeUpload = z.infer<typeof lifeUpload>;
export type LifeAsset = z.infer<typeof lifeAsset>;
export type LifeReceiptCandidate = z.infer<typeof lifeReceiptCandidate>;
export type LifeReceiptLine = z.infer<typeof lifeReceiptLine>;
export type LifeReceipt = z.infer<typeof lifeReceipt>;
export type LifeReceiptTarget = z.infer<typeof lifeReceiptTarget>;
export type LifeReceiptSettings = z.infer<typeof lifeReceiptSettings>;
export type LifeCommand = z.infer<typeof lifeCommand>;
export type LifeResult = z.infer<typeof lifeResult>;

export const clientSchemas = {
  lifeCloudSettings, lifeCloudScope, lifeCloudVersion, lifeCloudConflict, lifeCloudConflictPage, lifeCloudStatus,
  lifeReceiptCandidate, lifeReceiptLine, lifeReceipt, lifeReceiptTarget, lifeReceiptSettings,
  lifeWalletCondition, lifeWalletGroup, lifeWallet, lifeWalletChoice, lifeWalletMatch, lifeWalletSummary,
  clientClearRequest, clientClearScope, clientClearResult,
  lifeCategory, lifeCategoryChange, lifeCategorySuggestion, lifeCategoryPreview, lifePreference, lifePreferencePreview,
  lifePeer, lifeAsset, lifeUpload, lifeTransferPeer, lifeEntry, lifeCommand, lifeBucket, lifeOverview, lifeReport, lifeResult,
  acpRegistryEntry, acpRegistry, acpCandidates, acpRegistryChange,
  clientPermissionRule, clientPermissionEvent, clientPermissions,
  clientLoginProgress, clientBotRevision, clientBotSync, clientKernelAccess, clientKernelQuery, clientKernelChoice, clientKernelModel, clientKernelCatalog, clientToolPermission,
  providerProbe, providerTestResult, clientReleaseNotes, harnessDevice, harnessPairRequest, harnessHandback, harnessRelayState, harnessPairInput,
  harnessTerminalInput, harnessTerminalSize, harnessSessionAddress, workspaceDocumentSave, scienceSeat, newsCompanion,
  clientCapabilities, clientModule, relayPair, workspaceTodoChange, clientSession, clientLease, clientReadState, clientModel,
};
export type ProviderProbe = z.infer<typeof providerProbe>;
export type ProviderTestResult = z.infer<typeof providerTestResult>;
export type ClientReleaseNotes = z.infer<typeof clientReleaseNotes>;
export type HarnessDevice = z.infer<typeof harnessDevice>;
export type HarnessPairRequest = z.infer<typeof harnessPairRequest>;
export type HarnessHandback = z.infer<typeof harnessHandback>;
export type HarnessRelayState = z.infer<typeof harnessRelayState>;
export type HarnessPairInput = z.infer<typeof harnessPairInput>;
export type HarnessTerminalInput = z.infer<typeof harnessTerminalInput>;
export type HarnessTerminalSize = z.infer<typeof harnessTerminalSize>;
export type HarnessSessionAddress = z.infer<typeof harnessSessionAddress>;
export type WorkspaceDocumentSave = z.infer<typeof workspaceDocumentSave>;
export type ScienceSeat = z.infer<typeof scienceSeat>;
export type NewsCompanion = z.infer<typeof newsCompanion>;
export type ClientCapabilities = z.infer<typeof clientCapabilities>;
export type RelayPair = z.infer<typeof relayPair>;
export type WorkspaceTodoChange = z.infer<typeof workspaceTodoChange>;
export type ClientSession = z.infer<typeof clientSession>;
export type ClientLease = z.infer<typeof clientLease>;
export type ClientReadState = z.infer<typeof clientReadState>;
export type ClientModel = z.infer<typeof clientModel>;
export type ClientLoginProgress = z.infer<typeof clientLoginProgress>;
export type ClientBotRevision = z.infer<typeof clientBotRevision>;
export type ClientClearRequest = z.infer<typeof clientClearRequest>;
export type ClientClearScope = z.infer<typeof clientClearScope>;
export type ClientClearResult = z.infer<typeof clientClearResult>;
export type ClientBotSync = z.infer<typeof clientBotSync>;
export type AcpRegistryEntry = z.infer<typeof acpRegistryEntry>;
export type AcpRegistry = z.infer<typeof acpRegistry>;
export type AcpCandidates = z.infer<typeof acpCandidates>;
export type AcpRegistryChange = z.infer<typeof acpRegistryChange>;
export type ClientKernelAccess = z.infer<typeof clientKernelAccess>;
export type ClientKernelQuery = z.infer<typeof clientKernelQuery>;
export type ClientKernelChoice = z.infer<typeof clientKernelChoice>;
export type ClientKernelModel = z.infer<typeof clientKernelModel>;
export type ClientPermissions = z.infer<typeof clientPermissions>;
export type ClientPermissionRule = z.infer<typeof clientPermissionRule>;
export type ClientToolPermission = z.infer<typeof clientToolPermission>;
export type ClientKernelCatalog = z.infer<typeof clientKernelCatalog>;
