import type {
  HarnessAcpBridge,
  HarnessAcpRequestError,
  HarnessBrowserBridge,
  HarnessHost,
  HarnessRemoteBridge,
  HarnessRemoteRequestError,
} from "@coda/harness";
import {
  browserSessions,
  browserSidebarRequest,
  requestBrowserSidebar,
  setBrowserSidebarState,
} from "@/components/builtinTools/browser/browserState";
import { harnessAcpApiBase } from "@coda/contracts/harnessAcp";
import { onFileDrop } from "@/lib/fileDrop";
import { notifyAttention } from "@/lib/notifications";
import { harnessRemoteApiBase } from "@coda/contracts/harnessRemote";
import router from "@/router";
import harnessMark from "@/components/bot/harnessMark.vue";
import pixelStatusIcon from "@coda/bot-ui/pixelStatusIcon";
import thinkingSlider from "@/components/thinkingSlider.vue";
import { modelIcon } from "@coda/model-icons";
import settingsPanel from "@/components/settings/index.vue";
import agent from "@/components/agent/index.vue";
import kernelChooser from "@/components/kernels/kernelChooser.vue";
import kernelModelList from "@/components/kernels/kernelModelList.vue";
import { agentScopeKey } from "@/components/agent/scope";
import workspacePicker from "@/components/workspacePicker.vue";
import memoryPanel from "@/components/memory/memoryPanel.vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@coda/ui/actionButton";
import composerLight from "@coda/bot-ui/composerLight";
import imageEditor from "@/components/ui/imageEditor/index.vue";
import imageGenCard from "@coda/bot-ui/imageGenCard";
import spinnerIcon from "@coda/ui/spinnerIcon";
import trajectoryGraph from "@/components/ui/trajectoryGraph/trajectoryGraph.vue";
import dropdownMenu from "@coda/ui/dropdownMenu";
import dropdownItem from "@coda/ui/dropdownItem";
import modalDialog from "@coda/ui/modalDialog";
import popoverPanel from "@coda/ui/popoverPanel";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import checkBox from "@coda/ui/checkBox";
import textInput from "@coda/ui/textInput";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import useWorkspaceFiles, { isMediaFile } from "@/lib/workspaceFiles";
import { readClipboardFiles, readClipboardText, writeClipboardText } from "@/lib/clipboard";
import { openExternalUrl } from "@/lib/externalLinks";
import { clientId } from "@/lib/projectLease";
import { useHarnessWorkspaceStore } from "@/stores/harnessWorkspace";
import { isStandaloneApp } from "@/lib/appProduct";
import { hostCapabilities } from "@/lib/host";
import { envelopeCode, kernelHeaders, kernelRequest } from "@/lib/kernelAcp";
import { kernelUpdateIds } from "@/lib/kernelUpdates";
import { reportKernelIssue } from "@/lib/kernelFeedback";
import { kernelPrefs, kernelRegistry, rememberKernel } from "@/lib/kernelPrefs";
import { hasInsetTitlebar, isDesktop, isLinuxWindow, isRemoteConnection } from "@/lib/platform";
import { paneContext, paneNarrowScreen } from "@/lib/paneContext";
import { appMode, pendingHarnessDirectory, pendingHarnessNewsDraft, pendingHarnessPulseTarget } from "@/lib/appMode";
import { appShortcutHintFor, matchAppShortcut } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import { keptHarnessRoute, registerHarnessLeaveGuard } from "@/lib/modeRoute";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadHarnessModule } from "@/lib/harnessSource";
import { defineAsyncComponent } from "vue";

// Coda Harness（@coda/harness）只经这里接入：宿主在加载前注入 HarnessHost，路由只经 loadHarness() 取用其公开入口。

function remoteError(status: number, code: string, message: string, hostId?: string): HarnessRemoteRequestError {
  return Object.assign(new Error(message), { status, code }, hostId ? { hostId } : {});
}

// 出错的主机（如经跳板连接时指纹变化的那一跳）在 `data.hostId`。
function envelopeHostId(result: unknown) {
  const hostId = (result as { data?: { hostId?: unknown } | null } | null)?.data?.hostId;
  return typeof hostId === "string" ? hostId : undefined;
}

async function remoteRequest<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const headers: Record<string, string> = kernelHeaders();
  if (body !== undefined) headers["Content-Type"] = "application/json";
  let response: Response;
  try {
    response = await fetch(`${harnessRemoteApiBase}${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw remoteError(0, "", "无法连接本机服务，请稍后重试");
  }
  const result = await response.json().catch(() => null) as { code?: unknown; data?: T; message?: unknown } | null;
  if (!response.ok) {
    const message = typeof result?.message === "string" && result.message ? result.message : `远程请求失败（${response.status}）`;
    throw remoteError(response.status, envelopeCode(result), message, envelopeHostId(result));
  }
  return result?.data as T;
}

// NDJSON 事件流：逐行解析，空行为心跳；流被服务端结束时视为中断，由调用方重连。
async function remoteStream(path: string, onEvent: (event: unknown) => void, signal: AbortSignal) {
  const response = await fetch(`${harnessRemoteApiBase}${path}`, { headers: kernelHeaders(), signal });
  if (!response.ok) {
    const result = await response.json().catch(() => null);
    throw remoteError(response.status, envelopeCode(result), typeof result?.message === "string" ? result.message : `事件流请求失败（${response.status}）`);
  }
  if (!response.body) throw remoteError(0, "", "未收到事件流");
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      pending += value ?? "";
      const lines = pending.split("\n");
      pending = done ? "" : lines.pop() ?? "";
      for (const line of lines) if (line.trim()) onEvent(JSON.parse(line));
      if (done) throw remoteError(0, "", "事件流连接已中断");
    }
  } finally {
    await reader.cancel().catch(() => {});
  }
}

async function openExternal(url: string) {
  if (!/^https?:\/\//i.test(url)) throw new Error("只允许打开 http / https 链接");
  if (!openExternalUrl(url)) throw new Error("链接地址无效");
}

// 路径可能来自会话内容：只收本机（含 WSL）的完整路径，不去访问网络上的其他主机。
const localFullPath = /^(?:\/(?![\\/])|[a-z]:[\\/]|[\\/]{2}wsl(?:\$|\.localhost)[\\/])/iu;

async function revealInFileManager(path: string) {
  if (!localFullPath.test(path)) throw new Error("只能定位本机上的完整路径");
  // 后端收「目录 + 其中的相对路径」。以分隔符结尾时没有名称，用 `.` 指目录本身：空串是打开它，macOS 上会启动应用。
  const name = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1;
  await useWorkspaceFiles(path.slice(0, name)).reveal(path.slice(name) || ".");
}

const remote: HarnessRemoteBridge = {
  request: remoteRequest,
  stream: remoteStream,
  revealInFileManager,
  openExternal,
  writeClipboard: writeClipboardText,
  readClipboard: readClipboardText,
  readClipboardFiles: isLinuxWindow ? readClipboardFiles : undefined,
  onFileDrop,
  // 经本机运行时让桌面外壳发起系统拖拽；Linux WebKitGTK 暂不支持向外系统拖出文件，不暴露入口以免先下载到本地再报错。
  startFileDrag: isLinuxWindow ? undefined : async paths => { await remoteRequest("POST", "/stages/drag", { paths }); },
};

const acp: HarnessAcpBridge = {
  request: kernelRequest,
  async stream(path: string, onEvent: (event: unknown) => void, signal: AbortSignal) {
    const response = await fetch(`${harnessAcpApiBase}${path}`, { headers: kernelHeaders(), signal });
    if (!response.ok) {
      const result = await response.json().catch(() => null);
      throw Object.assign(
        new Error(typeof result?.message === "string" && result.message ? result.message : `ACP 事件流请求失败（${response.status}）`),
        { status: response.status, code: envelopeCode(result) },
      ) as HarnessAcpRequestError;
    }
    if (!response.body) throw Object.assign(new Error("未收到 ACP 事件流"), { status: 0, code: "" }) as HarnessAcpRequestError;
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let pending = "";
    try {
      while (true) {
        const { value, done } = await reader.read();
        pending += value ?? "";
        const lines = pending.split("\n");
        pending = done ? "" : lines.pop() ?? "";
        for (const line of lines) if (line.trim()) onEvent(JSON.parse(line));
        if (done) throw Object.assign(new Error("ACP 事件流连接已中断"), { status: 0, code: "" }) as HarnessAcpRequestError;
      }
    } finally {
      await reader.cancel().catch(() => {});
    }
  },
};

const browser: HarnessBrowserBridge = {
  sessions: browserSessions,
  sidebarRequest: browserSidebarRequest,
  openInSidebar: requestBrowserSidebar,
  setSidebarState: setBrowserSidebarState,
};

function createHarnessHost(): HarnessHost {
  return {
    remote,
    acp,
    browser,
    workspace: useHarnessWorkspaceStore(),
    pendingDirectory: pendingHarnessDirectory,
    pendingPulseTarget: pendingHarnessPulseTarget,
    pendingNewsDraft: pendingHarnessNewsDraft,
    useWorkspaceFiles,
    isMediaFile,
    leaseClientId: clientId,
    hostCapabilities: {
      agent: hostCapabilities.agent,
      kernelManage: isDesktop && !isRemoteConnection,
    },
    kernelPrefs,
    kernelRegistry,
    kernelUpdateIds,
    reportKernelIssue: isDesktop && !isRemoteConnection ? reportKernelIssue : undefined,
    rememberKernel,
    hasInsetTitlebar,
    isStandaloneApp,
    narrowScreen: paneNarrowScreen("harness"),
    pane: paneContext("harness"),
    appMode,
    useMenuCommand,
    appShortcutHint: appShortcutHintFor,
    isAppShortcut: event => Boolean(matchAppShortcut(event)),
    agentScopeKey,
    toast,
    confirmDialog,
    notifyAttention,
    exitHarness: () => router.push("/coda"),
    // 切到其他一级入口时 Harness 页面留在后台；关闭或删除 Harness 时先清掉保留的路由，照常走离开确认。
    staysInBackground: () => Boolean(keptHarnessRoute.value),
    registerLeaveGuard: registerHarnessLeaveGuard,
    components: {
      agent,
      kernelChooser,
      kernelModelList,
      settings: settingsPanel,
      workspacePicker,
      actionButton,
      dropdownMenu,
      dropdownItem,
      modalDialog,
      popoverPanel,
      selectBox,
      selectOption,
      checkBox,
      textInput,
      memoryPanel,
      harnessMark,
      thinkingSlider,
      modelIcon,
      glowField: composerLight,
      imageGenCard,
      imageEditor,
      spinnerIcon,
      pixelStatusIcon,
      markdownView: defineAsyncComponent(() => import("@/components/harnessMarkdown.vue")),
      messageMarkdown,
      browserPane: defineAsyncComponent(() => import("@/components/builtinTools/browser/browserSidebarPane.vue")),
      browserPreview: defineAsyncComponent(() => import("@/components/builtinTools/browser/browserPanel.vue")),
      trajectoryGraph,
    },
  };
}

let host: HarnessHost | undefined;

export async function loadHarness() {
  await ensureElementPlus();
  const harness = await loadHarnessModule();
  harness.installHarness(host ??= createHarnessHost());
  return harness;
}
