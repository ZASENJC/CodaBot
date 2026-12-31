import { onUnmounted, ref, watch } from "vue";
import type { ClientKernelCompatibility } from "@coda/contracts/clientPolicy";
import {
  harnessKernelsApi,
  type ClientKernelInstall,
  type KernelInfo,
  type KernelInstallTarget,
  type KernelJob,
  type KernelSource,
} from "@coda/contracts/harnessKernels";
import { knownKernels, kernelUpdatePrefs, checkRegistryUpdates } from "./kernelUpdates";
import { toast } from "@/components/ui/toast";

// 本机内核的安装状态与操作（设计 harnessKernelManagerDesign）：设置页与 Harness、Science 的内核选择页共用。
// 安装、更新都要主人点击确认，页面只传内核与动作。
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

export type KernelInstallRequest = ClientKernelInstall & { kernel: KernelInfo["kernel"]; target: KernelInstallTarget };

export const isRunning = (item: KernelInfo) => item.job?.phase === "running";
export const isFailed = (item: KernelInfo) => item.job?.phase === "failed";

/** 本机现在能运行的内核。 */
export async function usableKernels(): Promise<KernelInfo["kernel"][]> {
  const response = await fetch(harnessKernelsApi, { headers, signal: AbortSignal.timeout(20_000) });
  const result = await response.json().catch(() => null) as { data?: { kernels?: KernelInfo[] } } | null;
  return (result?.data?.kernels ?? []).filter(item => item.available).map(item => item.kernel);
}

/** `active` 为假时不读取、不轮询；`onSettled` 在一次安装任务结束后调用。 */
export function useLocalKernels(active: () => boolean, onSettled?: () => void | Promise<void>) {
  const kernels = ref<KernelInfo[]>([]);
  const checking = ref(false);
  const error = ref("");
  const lifetime = new AbortController();
  // 晚到的旧响应不能盖掉新状态。
  let loadSeq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function request<T>(path: string, body?: unknown): Promise<T> {
    const response = await fetch(`${harnessKernelsApi}${path}`, {
      method: body === undefined ? "GET" : "POST",
      headers: body === undefined ? headers : { ...headers, "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      // 登记可能仍在安装。面板卸载后也要收到提交结果，让工作台刷新选择器。
      signal: path === "/registry" && body !== undefined ? undefined : lifetime.signal,
    });
    const result = await response.json().catch(() => null) as { data?: T; message?: unknown } | null;
    if (!response.ok || !result?.data) {
      throw new Error(typeof result?.message === "string" && result.message ? result.message : `请求失败（${response.status}）`);
    }
    return result.data;
  }

  async function load(check?: "1" | "force") {
    const mode = check === "1" && !kernelUpdatePrefs.value.automatic ? "local" : check;
    const seq = ++loadSeq;
    if (check) checking.value = true;
    try {
      const data = request<{ kernels: KernelInfo[] }>(mode ? `?check=${mode}` : "");
      const [{ kernels: next }, catalogError] = await Promise.all([
        data, check === "force" ? checkRegistryUpdates(lifetime.signal).then(() => "", () => "暂时无法检查通用 ACP 更新") : "",
      ]);
      if (seq !== loadSeq) {
        // 检查更新的结果已存在后端，重新取一次状态即可。
        if (check) {
          await load();
          await onSettled?.();
        }
        return;
      }
      const wasRunning = kernels.value.filter(isRunning).map(item => item.kernel);
      kernels.value = next;
      knownKernels.value = next;
      error.value = catalogError;
      if (check || next.some(item => wasRunning.includes(item.kernel) && !isRunning(item))) await onSettled?.();
    } catch (cause) {
      if (!lifetime.signal.aborted && seq === loadSeq) error.value = (cause as Error).message;
    } finally {
      if (check) checking.value = false;
    }
    // 只在有任务时轮询。
    clearTimeout(timer);
    if (active() && !lifetime.signal.aborted && kernels.value.some(isRunning)) timer = setTimeout(() => void load(), 1000);
  }

  async function post(path: string, body: unknown): Promise<boolean> {
    try {
      await request(`/${path}`, body);
      await load();
      return true;
    } catch (cause) {
      if (!lifetime.signal.aborted) toast.error((cause as Error).message);
      if (path === "install" && !lifetime.signal.aborted) await load();
      return false;
    }
  }

  watch(active, on => {
    if (!on) clearTimeout(timer);
  });
  onUnmounted(() => {
    clearTimeout(timer);
    lifetime.abort();
  });

  return { kernels, checking, error, disposed: () => lifetime.signal.aborted, request, load, post };
}

export function sourceLabel(source: KernelSource | null): string {
  switch (source?.kind) {
    case "official": return "官方安装";
    case "npm": return "npm 安装";
    case "brew": return `Homebrew · ${source.name}`;
    case "winget": return "WinGet 安装";
    case "managed": return "Coda 安装";
    default: return "安装方式未知";
  }
}

const formatMb = (bytes: number) => `${(bytes / 1024 / 1024).toFixed(0)} MB`;
export const jobPercent = (job: KernelJob | null) => (job?.total ? (job.received / job.total) * 100 : 0);

/** 安装状态一行字：任务进度、失败原因或安装来源。 */
export function compatibilityLabel(state?: ClientKernelCompatibility | null) {
  switch (state?.level) {
    case "verified": return "已验证兼容";
    case "basic": return "基本兼容";
    case "partial": return "部分兼容";
    case "blocked": return "不兼容";
    default: return "尚未验证";
  }
}

export function compatibilityDetails(state?: ClientKernelCompatibility | null) {
  const labels: Record<string, string> = { steering: "回合中插话", fork: "会话分叉", usage: "额度查询" };
  const disabled = state?.disabled.map(key => labels[key]).filter(Boolean);
  return [
    state?.reason,
    state?.minimumClient && `需要 Coda ${state.minimumClient} 或更新版本`,
    disabled?.length && `当前停用 ${disabled.join("、")}`,
    state?.protocolIssue && "内核发来了暂不支持的交互请求，已拒绝该请求",
  ].filter(Boolean).join("。");
}

export function describeKernel(item: KernelInfo): string {
  const job = item.job;
  if (job?.phase === "running") {
    return job.total ? `${job.step}（${formatMb(job.received)} / ${formatMb(job.total)}）` : `${job.step}…`;
  }
  if (job?.phase === "failed") return job.error ?? "操作失败";
  if (job?.phase === "completed" && job.note) return job.note;
  if (!item.path && (item.kernel === "claude" || item.kernel === "grok")) return item.error || `请安装官方 ${item.label} CLI`;
  if (!item.path) return "未安装";
  const source = sourceLabel(item.source);
  if (item.compatibility.level === "blocked" && item.compatibility.reason) return item.compatibility.reason;
  if (item.errorCode === "DSH_VERSION_UNSUPPORTED") return `${source}，Coda 暂不支持这个版本`;
  if (item.error) return item.error;
  if (item.kernel === "dsh" && !item.available) return `${source}，当前版本尚未验证`;
  if (item.candidate?.level === "blocked") return `${source}，${item.candidate.reason || "当前渠道的新版不兼容"}`;
  if (item.release.failed && !item.updateAvailable) return `${source}，暂时无法取得渠道版本`;
  if (item.release.upstreamAvailable && !item.updateAvailable) {
    return `${source}，官方已发布 ${item.release.upstream}，${item.kernel === "dsh" ? "等待兼容验证" : "等待当前渠道更新"}`;
  }
  if (!item.updateAvailable) return source;
  return item.source?.kind === "unknown"
    ? `${source}，有新版 ${item.latest}，请用原来的方式更新`
    : `${source}，可更新到 ${item.latest}`;
}

export function installAction(item: KernelInfo): "安装" | "更新" | "选择兼容版本" | "" {
  if (item.candidate?.level === "blocked" || (item.kernel === "dsh" && !item.latest)) return "";
  if (!item.path) return item.kernel === "grok" || item.kernel === "claude" ? "" : "安装";
  if (item.kernel === "dsh" && !item.available) return "选择兼容版本";
  // dsh 总能改用 Coda 新装的一份，来源不明也可以处理。
  if (item.updateAvailable && (item.kernel === "dsh" || item.source?.kind !== "unknown")) return "更新";
  return "";
}
