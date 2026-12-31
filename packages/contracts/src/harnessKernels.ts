// 本机内核管理（`/api/harness/kernels*`，Harness 与 Science 共用）前后端契约，与 `crates/codaRuntime/src/routes/harnessKernels` 对应。
import type { AcpVendor, LocalAcpVendor } from "./harnessAcp";
import type { ClientKernelCompatibility, ClientKernelRelease } from "./clientPolicy";
export type { ClientKernelInstall, ClientKernelRelease, AcpRegistry, AcpRegistryChange, AcpCandidates, AcpRegistryEntry } from "./clientPolicy";

export const harnessKernelsApi = "/api/harness/kernels";

export type KernelSource =
  | { kind: "official" }
  | { kind: "npm"; prefix: string }
  | { kind: "brew"; cask: boolean; name: string }
  | { kind: "winget" }
  | { kind: "managed" }
  | { kind: "unknown" };

/** 安装目标：`official` 官方安装器全新安装，`update` 按原方式更新；`dsh` 另有 `managed`（Coda 新装）与 `existing`（更新用户原有的）。 */
export type KernelInstallTarget = "official" | "update" | "managed" | "existing";

export type KernelJob = {
  action: "install" | "update" | "pluginImport" | "pluginUpdate" | "pluginRemove";
  phase: "running" | "completed" | "failed" | "cancelled";
  step: string;
  received: number;
  total: number | null;
  cancellable: boolean;
  error: string | null;
  code: string | null;
  note: string | null;
  plugin: string | null;
  /** 被拦下、等主人确认的安装脚本所属的包。 */
  blockedBuilds: string[];
  log: string[];
};

export type KernelInfo = {
  kernel: AcpVendor;
  label: string;
  path: string | null;
  configuredPath: string;
  version: string | null;
  available: boolean;
  error: string | null;
  errorCode: string | null;
  source: KernelSource | null;
  latest: string | null;
  release: ClientKernelRelease;
  compatibility: ClientKernelCompatibility;
  candidate?: ClientKernelCompatibility | null;
  recommended?: string | null;
  updateAvailable: boolean;
  job: KernelJob | null;
  dsh?: {
    supported: string[];
    existing: { revision: string; path: string; version: string | null; supported: boolean; source: KernelSource } | null;
    /** Coda 已装好的版本，新的在前。 */
    managed: string[];
    /** 正在使用的 Coda 自装版本；使用原有的时为空。 */
    active: string | null;
  } | null;
};

export type KernelPlugin = {
  profile: string;
  name: string;
  version: string | null;
  description: string | null;
  enabled: boolean;
  kind: "usable" | "webOnly" | "dependency" | "unknown";
  registry: boolean;
  origin: string;
  inCoda: boolean;
};

export type KernelPluginRequest = {
  action: "import" | "update" | "remove";
  name: string;
  profile?: string;
  allowBuilds?: string[];
};

/** 传给宿主反馈表单的最小摘要。操作来自本地目录，不能传请求正文或原始错误。 */
export type KernelIssue = {
  vendor: LocalAcpVendor;
  stage: "settings" | "update" | "connect" | "prompt" | "action" | "protocol";
  version?: string | null;
  operation?: string;
  code?: string | null;
  bridge?: boolean;
  capabilities?: string[];
};

/** 切换条上的一个内核；同一内核的本机与远程共用一个图标。 */
export type HarnessKernelFamily = LocalAcpVendor | "claudeCode";

export const kernelLabels: Readonly<Record<AcpVendor | "claudeCode", string>> = {
  agy: "Antigravity",
  claudeCode: "Claude Code",
  codex: "Codex",
  dsh: "DeepSeek Harness",
  grok: "Grok Build",
  claude: "Claude Code（本机）",
};

/** 界面偏好：切换条隐藏哪些内核、打开工程和新建对话时用哪个（空串为沿用上次使用的）。 */
export interface HarnessKernelPrefs {
  readonly hidden: readonly HarnessKernelFamily[];
  readonly default: HarnessKernelFamily | "";
  /** Harness 上次使用的内核。 */
  readonly last: HarnessKernelFamily | "";
  /** Science 单聊上次使用的内核，只会是本机内核。 */
  readonly science: AcpVendor | "";
}
