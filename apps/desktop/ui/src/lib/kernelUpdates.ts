import { computed, shallowRef, watch } from "vue";
import { clientApi } from "@coda/contracts/clientApi";
import { isGenericAcpVendor } from "@coda/contracts/harnessAcp";
import type { AcpCandidates, AcpRegistry, AcpRegistryEntry, KernelInfo } from "@coda/contracts/harnessKernels";
import { toast } from "@/components/ui/toast";
import { settings, settingsStorage } from "@/stores/settings";
import { harnessAvailable } from "./appMode";
import { kernelHeaders, kernelRequest } from "./kernelAcp";
import { dispatchMenuCommand } from "./menuCommand";
import { requestSettingsReveal, revealInOpenSettings } from "./settingsReveal";

const key = "coda.harness.kernelUpdates";
const interval = 6 * 60 * 60 * 1000;
type Versions = Record<string, string>;
type Options = { automatic: boolean; reminders: boolean; ignored: Versions; seen: Versions };

export const kernelUpdatePrefs = computed<Options>(() => {
  const value = (settings.value.stores as Record<string, Partial<Options>> | undefined)?.[key];
  return {
    automatic: value?.automatic !== false, reminders: value?.reminders !== false,
    ignored: value?.ignored ?? {}, seen: value?.seen ?? {},
  };
});

export function setUpdatePrefs(patch: Partial<Options>) {
  settingsStorage.setItem(key, JSON.stringify({ ...kernelUpdatePrefs.value, ...patch }));
}

export const knownKernels = shallowRef<readonly KernelInfo[]>([]);
export const registryUpdates = shallowRef<AcpRegistryEntry[]>([]);

export function offeredVersion(item: KernelInfo) {
  if (!item.path || item.job?.phase === "running" || item.candidate?.level === "blocked") return undefined;
  if (item.kernel === "dsh" && !item.available) return item.release.upstreamAvailable ? item.release.upstream : undefined;
  if (item.updateAvailable && item.latest) return item.latest;
  return item.release.upstreamAvailable ? item.release.upstream : undefined;
}

export function ignoreUpdate(id: string, version?: string) {
  const ignored = { ...kernelUpdatePrefs.value.ignored };
  if (version) ignored[id] = version;
  else delete ignored[id];
  setUpdatePrefs({ ignored });
}

const offers = computed(() => {
  const updates = new Map<string, { label: string; version: string }>();
  function offer(id: string, label: string, version?: string) {
    if (version && kernelUpdatePrefs.value.ignored[id] !== version) updates.set(id, { label, version });
  }
  for (const item of knownKernels.value) offer(item.kernel, item.label, offeredVersion(item));
  if (harnessAvailable.value) {
    for (const item of registryUpdates.value) offer(item.kernel, item.label, item.revision);
  }
  return updates;
});
export const kernelUpdateIds = computed(() => [...offers.value.keys()]);
export const hasKernelUpdate = computed(() => kernelUpdateIds.value.length > 0);

function notify() {
  const prefs = kernelUpdatePrefs.value;
  if (!prefs.reminders || !prefs.automatic) return;
  const fresh = [...offers.value].filter(([id, item]) => prefs.seen[id] !== item.version);
  if (!fresh.length) return;
  const seen = { ...prefs.seen };
  for (const [id, item] of fresh) seen[id] = item.version;
  setUpdatePrefs({ seen });
  toast.info({
    title: "本机内核有更新", duration: 9000, showClose: true,
    message: `${fresh.map(([, item]) => item.label).join("、")} · 查看版本与兼容状态`,
    onClick() {
      if (revealInOpenSettings("kernels")) return;
      requestSettingsReveal("kernels");
      dispatchMenuCommand("settings");
    },
  });
}

let registrySequence = 0;
export async function checkRegistryUpdates(signal: AbortSignal) {
  const mine = ++registrySequence;
  if (!harnessAvailable.value) return;
  const { kernels } = await kernelRequest<AcpRegistry>("GET", "/registry", undefined, signal);
  const existing = kernels.filter(item => isGenericAcpVendor(item.kernel) && item.source === "npm");
  let candidates: AcpRegistryEntry[] = [];
  if (existing.length) {
    const response = await fetch(`${clientApi.harnessKernelCandidates.path}?source=official`, {
      headers: kernelHeaders(), signal: AbortSignal.any([signal, AbortSignal.timeout(20_000)]),
    });
    if (!response.ok) throw new Error("暂时无法读取 ACP 官方目录");
    const result = await response.json() as { data: AcpCandidates };
    candidates = result.data.candidates.filter(item =>
      existing.some(entry => item.kernel === entry.kernel && item.revision !== entry.revision));
  }
  if (mine === registrySequence && !signal.aborted && harnessAvailable.value) registryUpdates.value = candidates;
}

export function clearRegistryUpdate(id: string) {
  registrySequence++;
  registryUpdates.value = registryUpdates.value.filter(item => item.kernel !== id);
}

// 只有本机主窗口负责主动提醒。用户关闭检查或退出时停止等待，不启动任何安装。
export function startKernelUpdates() {
  const stop = watch(() => kernelUpdatePrefs.value.automatic, (enabled, _previous, cleanup) => {
    if (!enabled) return;
    const lifetime = new AbortController();
    let running = false;
    let last = 0;
    async function check() {
      if (running || lifetime.signal.aborted || Date.now() - last < interval) return;
      running = true;
      last = Date.now();
      const signal = AbortSignal.any([lifetime.signal, AbortSignal.timeout(60_000)]);
      const before = knownKernels.value;
      const refresh = async () => {
        const response = await fetch(`${clientApi.harnessKernelList.path}?check=auto`, { headers: kernelHeaders(), signal });
        if (!response.ok) return;
        const result = await response.json() as { data: { kernels: KernelInfo[] } };
        if (!signal.aborted && before === knownKernels.value) knownKernels.value = result.data.kernels;
      };
      await Promise.allSettled([refresh(), checkRegistryUpdates(signal)]);
      if (!lifetime.signal.aborted) notify();
      running = false;
    }
    void check();
    const timer = setInterval(check, interval);
    window.addEventListener("focus", check);
    cleanup(() => {
      lifetime.abort();
      clearInterval(timer);
      window.removeEventListener("focus", check);
    });
  }, { immediate: true });
  return stop;
}
