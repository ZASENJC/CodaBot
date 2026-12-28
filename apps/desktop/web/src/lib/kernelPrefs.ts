import { computed, ref } from "vue";
import { isGenericAcpVendor, type AcpVendor } from "@coda/contracts/harnessAcp";
import { kernelLabels, type HarnessKernelFamily, type HarnessKernelPrefs } from "@coda/contracts/harnessKernels";
import { settings, settingsStorage } from "@/stores/settings";

// 存在应用设置里：多个窗口共用一份，手机接力也按它选默认内核（`routes/harnessRelay/kernels.rs` 读取）。
const storageKey = "coda.harness.kernelPrefs";

type QueueCheck = (id: HarnessKernelFamily) => boolean;
const queueChecks = new Set<QueueCheck>();

// 分屏的各个 Harness 页面都能阻止丢弃待发消息。登记完成通知独立于设置弹窗的生命周期。
export const kernelRegistry = {
  revision: ref(0),
  registerQueueCheck(check: QueueCheck) {
    queueChecks.add(check);
    return () => { queueChecks.delete(check); };
  },
  hasQueue(id: HarnessKernelFamily) {
    return [...queueChecks].some(check => check(id));
  },
};

/** 与 Harness 顶栏切换条同序。 */
export const kernelFamilies: readonly { id: HarnessKernelFamily; label: string }[] =
  (["agy", "claudeCode", "claude", "codex", "dsh", "grok"] as const).map(id => ({ id, label: kernelLabels[id] }));

function familyOf(value: unknown): HarnessKernelFamily | "" {
  if (isGenericAcpVendor(value)) return value;
  return kernelFamilies.find(item => item.id === value)?.id ?? "";
}

// 旧版本能选内置的 Coda，读到时按没有选过处理。
function clean(value: unknown): HarnessKernelPrefs {
  const raw = (value && typeof value === "object" ? value : {}) as Record<keyof HarnessKernelPrefs, unknown>;
  const listed = Array.isArray(raw.hidden) ? raw.hidden : [];
  const hidden = [...new Set(listed.map(familyOf).filter((id): id is HarnessKernelFamily => Boolean(id)))];
  // 是否至少还有一项可选，要等宿主读到本机登记项再判断。
  const preferred = familyOf(raw.default);
  const science = familyOf(raw.science);
  return {
    hidden,
    default: preferred && !hidden.includes(preferred) ? preferred : "",
    last: familyOf(raw.last),
    science: science === "claudeCode" || science === "claude" || science === "grok" || isGenericAcpVendor(science) ? "" : science,
  };
}

function stored(): unknown {
  const stores = settings.value.stores as Record<string, unknown> | undefined;
  if (stores && Object.hasOwn(stores, storageKey)) return stores[storageKey];
  // 旧版本存在页面本地存储里，下次改动时写进应用设置。
  try {
    return JSON.parse(localStorage.getItem(storageKey) ?? "null");
  } catch {
    return null;
  }
}

export const kernelPrefs = computed(() => clean(stored()));

function save(patch: Partial<HarnessKernelPrefs>) {
  const next = clean({ ...kernelPrefs.value, ...patch });
  if (JSON.stringify(next) !== JSON.stringify(kernelPrefs.value)) settingsStorage.setItem(storageKey, JSON.stringify(next));
}

export function setKernelShown(id: HarnessKernelFamily, shown: boolean) {
  const hidden = kernelPrefs.value.hidden.filter(item => item !== id);
  save({ hidden: shown ? hidden : [...hidden, id] });
}

export function forgetRegisteredKernel(id: HarnessKernelFamily, lastVisible: boolean) {
  const current = kernelPrefs.value;
  save({
    hidden: lastVisible ? [] : current.hidden.filter(item => item !== id),
    default: current.default === id ? "" : current.default,
    last: current.last === id ? "" : current.last,
  });
}

export function setDefaultKernel(id: HarnessKernelFamily | "") {
  save({ default: id });
}

/** Harness 换到某个内核时记下，下次打开沿用。 */
export function rememberKernel(id: HarnessKernelFamily) {
  save({ last: id });
}

export function rememberScienceKernel(id: AcpVendor) {
  save({ science: id });
}
