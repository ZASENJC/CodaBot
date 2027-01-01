import { computed, onScopeDispose, reactive, ref, shallowRef, watch } from "vue";
import { findEffortOption, findModelChoice, findModelOption, groupModelChoices, hasUsableModel, lostLinkedChoice, lostLinkedQuestion } from "@coda/contracts/acpModels";
import type { AcpConfigOption, AcpVendor } from "@coda/contracts/harnessAcp";
import { scienceApi, scienceErrorCode, scienceErrorMessage, type ScienceChatKernel } from "../../api";
import { useScienceHost } from "../../host";

/** 能承担单聊的本机内核。Claude Code 只有终端形态，不在其中。 */
const findMode = (options: readonly AcpConfigOption[]) => options.find(item =>
  item.id === "mode" || (item.category === "mode" && item.id !== "collaborationMode"));
const vendors: readonly AcpVendor[] = ["agy", "codex", "dsh"];
export const chatVendor = (value: unknown) => vendors.find(id => id === value);

/**
 * `loading`：刚换了研讨，记录还没读完，不知道该用哪个内核，这时不能发送；
 * `idle`：选好了内核、还没打开线程（翻看旧研讨时不启动内核，开始输入才启动）；
 * `choosing` / `login` / `noModels` / `failed`：对话区要给出对应的卡片。
 */
type State = "loading" | "idle" | "choosing" | "opening" | "ready" | "login" | "noModels" | "failed";

// 没装、版本不受支持或指定的路径不对：回到选择页，那里能看到原因并就地安装。
const missingCodes = new Set([
  "AGY_NOT_FOUND", "AGY_PATH_INVALID", "AGY_ACP_UNSUPPORTED",
  "DSH_NOT_FOUND", "DSH_PATH_INVALID", "DSH_VERSION_UNSUPPORTED",
  "CODEX_NOT_FOUND", "CODEX_PATH_INVALID", "CODEX_UNSUPPORTED",
]);

// 新研讨沿用上次给这个内核选的模型与强度，按工作区分开记。
const memoryKey = (directory: string, vendor: AcpVendor) => `coda.science.${vendor}.model:${directory}`;
type Choice = { model?: string; effort?: string };

function readChoice(directory: string, vendor: AcpVendor): Choice {
  try {
    const value = JSON.parse(localStorage.getItem(memoryKey(directory, vendor)) ?? "null") as Choice | null;
    return value && typeof value === "object" ? value : {};
  } catch {
    return {};
  }
}

function saveChoice(directory: string, vendor: AcpVendor, options: readonly AcpConfigOption[], picked: boolean) {
  const option = findModelOption(options);
  // 记住的旧编号对回来就是现在这个时保留它：换算后的不带分组，默认分组再变会变成别的分组。
  const known = readChoice(directory, vendor).model;
  // 只调了强度或模式、没选模型的，记住的关联账号模型这会儿用不了也留着，别当成主人换了付费账号。
  const kept = option && known && (findModelChoice(option, known)?.value === option.currentValue || (!picked && lostLinkedChoice(option, known)));
  const choice: Choice = { model: kept ? known : option?.currentValue, effort: findEffortOption(options)?.currentValue };
  try {
    localStorage.setItem(memoryKey(directory, vendor), JSON.stringify(choice));
  } catch {
    // 存储不可用时只在本次生效。
  }
}

function usable(view: ScienceChatKernel) {
  const option = findModelOption(view.options);
  return Boolean(option)
    && hasUsableModel(groupModelChoices(option!, view.router ?? undefined, view.kernel, view.kernel === "codex" && view.signedIn === false));
}

/** 单聊用的内核：选哪个、它的模型与强度、现在能不能发，以及是否放开权限。 */
export function useChatKernel(source: {
  directory: () => string;
  /** 当前研讨；还没建立的用预先生成的标识。 */
  sessionId: () => string;
  /** 这个研讨上次用的内核。 */
  used: () => AcpVendor | undefined;
  /** 单聊模式、研讨记录已读完，且页面不是引导预览。 */
  active: () => boolean;
  /** 已有对话：等主人要提问时再启动内核。 */
  lazy: () => boolean;
}) {
  const { confirmDialog, kernelPrefs, rememberKernel, toast, usableKernels } = useScienceHost();

  const vendor = ref<AcpVendor>();
  const state = ref<State>("loading");
  const view = shallowRef<ScienceChatKernel>();
  const message = ref("");
  const full = ref(false);
  // 只认最后一次打开的结果。
  let seq = 0;
  // 当前研讨，以及它的内核有没有选好。
  let scopeKey = "";
  let settled = false;
  type Queue = { tail: Promise<void>; size: number };
  let queues = new Map<AcpVendor | undefined, Queue>();
  const settling = ref(false);
  // 新线程没能套上记住的关联账号模型，还没问过主人能不能改用别的。
  let lost = false;

  const families = computed(() => {
    const shown = vendors.filter(id => !kernelPrefs.value.hidden.includes(id));
    return shown.length ? shown : vendors;
  });
  const options = computed(() => view.value?.options ?? []);

  const target = (id: AcpVendor) => ({
    directory: source.directory(),
    sessionId: source.sessionId(),
    kernel: id,
    full: full.value || undefined,
  });

  // 同一个研讨里同一个内核的打开线程与改选项逐个执行：同时进行会建出两个线程，发送也要等它们结束。
  // 各内核的线程互不相干，换内核不必等上一个启动完。
  function ownQueue() {
    let own = queues.get(vendor.value);
    if (!own) queues.set(vendor.value, own = { tail: Promise.resolve(), size: 0 });
    return own;
  }

  function enqueue(task: () => Promise<void>) {
    const own = ownQueue();
    own.size += 1;
    settling.value = true;
    own.tail = own.tail.then(task).finally(() => {
      own.size -= 1;
      if (own === queues.get(vendor.value)) settling.value = own.size > 0;
    });
    return own.tail;
  }

  function preferred(): AcpVendor | undefined {
    const used = source.used();
    if (used) return used;
    const { science, default: usual, last } = kernelPrefs.value;
    return families.value.find(id => id === science) ?? families.value.find(id => id === usual) ?? families.value.find(id => id === last);
  }

  // 没选过内核时，恰好只有一个能用就直接用它。
  async function settle() {
    const key = `${source.directory()}\0${source.sessionId()}`;
    if (key !== scopeKey) {
      // 换了研讨就立刻收回完全访问，不等记录读完。
      scopeKey = key;
      settled = false;
      seq += 1;
      queues = new Map();
      settling.value = false;
      full.value = false;
      state.value = "loading";
    }
    if (settled || !source.active()) return;
    settled = true;
    const turn = ++seq;
    view.value = undefined;
    message.value = "";
    let next = preferred();
    if (!next) {
      vendor.value = undefined;
      state.value = "opening";
      const found = (await usableKernels().catch(() => [])).filter(id => families.value.includes(id));
      if (turn !== seq) return;
      if (found.length === 1) next = found[0];
    }
    if (!next) {
      state.value = "choosing";
      return;
    }
    vendor.value = next;
    state.value = "idle";
    if (!source.lazy()) await open();
  }

  function fail(error: unknown) {
    const code = scienceErrorCode(error);
    message.value = scienceErrorMessage(error, "内核没有启动成功");
    if (code === "ACP_AUTH_REQUIRED") state.value = "login";
    else state.value = missingCodes.has(code) ? "choosing" : "failed";
  }

  // 新线程用上次选的模型与强度；目录里已经没有的跳过，其中关联账号的模型发送前再问主人。
  async function applyRemembered(current: ScienceChatKernel, turn: number) {
    if (!current.fresh) return current;
    const remembered = readChoice(source.directory(), current.kernel);
    for (const [find, saved] of [[findModelOption, remembered.model], [findEffortOption, remembered.effort]] as const) {
      const option = find(current.options);
      const value = option && saved ? findModelChoice(option, saved)?.value : undefined;
      if (!option || value === undefined || value === option.currentValue) continue;
      const next = await scienceApi.setChatOption({ ...target(current.kernel), optionId: option.id, value }).catch(() => undefined);
      if (turn !== seq) return current;
      if (next) current = next;
    }
    return current;
  }

  /** 打开当前内核的线程；已经打开过的不重复，除非要求重来。 */
  function open(again = false) {
    const id = vendor.value;
    if (!id || (!again && state.value !== "idle")) return ownQueue().tail;
    const turn = ++seq;
    state.value = "opening";
    message.value = "";
    return enqueue(async () => {
      if (turn !== seq) return;
      try {
        // 刚登录 Coda 账号或模型桥还在连接时，模型目录晚一点才到，多取两次再下结论。
        for (let attempt = 0; ; attempt++) {
          const current = await applyRemembered(await scienceApi.openChatKernel(target(id)), turn);
          if (turn !== seq) return;
          view.value = current;
          lost = Boolean(current.fresh) && lostLinkedChoice(findModelOption(current.options), readChoice(source.directory(), current.kernel).model);
          if (usable(current)) {
            state.value = "ready";
            return;
          }
          if (attempt === 2) break;
          await new Promise(resolve => setTimeout(resolve, 900));
          if (turn !== seq) return;
        }
        state.value = "noModels";
      } catch (error) {
        if (turn === seq) fail(error);
      }
    });
  }

  function choose(id: AcpVendor) {
    if (!settled || !source.active()) return;
    if (vendor.value !== id) view.value = undefined;
    vendor.value = id;
    rememberKernel(id);
    void open(true);
  }

  /** 回到选择页。 */
  function chooseAgain() {
    seq += 1;
    state.value = "choosing";
  }

  function setOption(find: typeof findModelOption, value: string) {
    const id = vendor.value;
    const option = find(options.value);
    if (!id || !option || option.currentValue === value) return;
    const turn = seq;
    void enqueue(async () => {
      if (turn !== seq) return;
      try {
        const next = await scienceApi.setChatOption({ ...target(id), optionId: option.id, value });
        if (turn !== seq) return;
        view.value = next;
        if (find === findModelOption) lost = false;
        saveChoice(source.directory(), id, next.options, find === findModelOption);
      } catch (error) {
        toast.error(scienceErrorMessage(error, "没有切换成功"));
        // 滑块已经停在新位置，换个对象让它回到实际的值。
        if (turn === seq && view.value) view.value = { ...view.value };
      }
    });
  }

  // 模型目录会随登录与供应商变化：打开列表时重取，稍后再取一次拿到重算的结果。
  async function refresh() {
    if (state.value !== "ready") {
      void open();
      return;
    }
    const id = vendor.value;
    const turn = seq;
    for (const delay of [0, 1200]) {
      if (delay) await new Promise(resolve => setTimeout(resolve, delay));
      if (!id || turn !== seq || settling.value) return;
      const next = await scienceApi.openChatKernel(target(id)).catch(() => undefined);
      if (turn !== seq || settling.value) return;
      if (next) view.value = next;
    }
  }

  async function toggleFull() {
    if (full.value) {
      full.value = false;
      return;
    }
    const key = scopeKey;
    const confirmed = await confirmDialog
      .confirm("当前研讨调用已开放的 Coda 工具时将跳过普通审批。", "开启工具完全访问", {
        type: "warning",
        confirmButtonText: "开启",
        cancelButtonText: "取消",
      })
      .then(() => true, () => false);
    if (confirmed && key === scopeKey) full.value = true;
  }

  /** 发送前调用：等线程打开、选项改完，返回要用的内核；还不能用时返回空，对话区已显示原因。 */
  async function ready() {
    await open();
    const turn = seq;
    if (state.value === "ready" && lost && view.value) {
      // 打开之后关联站点才读到的，这时补套上；仍然没有的先问主人。
      const current = await applyRemembered(view.value, turn);
      if (turn !== seq) return undefined;
      view.value = current;
      const option = findModelOption(current.options);
      if (option && lostLinkedChoice(option, readChoice(source.directory(), current.kernel).model)) {
        const agreed = await confirmDialog
          .confirm(lostLinkedQuestion(option), "换用别的模型", { type: "warning", confirmButtonText: "改用并发送", cancelButtonText: "取消" })
          .then(() => true, () => false);
        if (!agreed || turn !== seq) return undefined;
      }
      lost = false;
    }
    return state.value === "ready" ? vendor.value : undefined;
  }

  /** 发送时内核报告的问题：要登录或没装好的，换成对应的卡片。 */
  function reject(error: unknown) {
    const code = scienceErrorCode(error);
    if (code !== "ACP_AUTH_REQUIRED" && !missingCodes.has(code)) return false;
    seq += 1;
    fail(error);
    return true;
  }

  watch(() => [source.active(), source.directory(), source.sessionId()], () => void settle(), { immediate: true });
  onScopeDispose(() => {
    seq += 1;
  });

  return reactive({
    vendor,
    state,
    families,
    options,
    router: computed(() => view.value?.router ?? undefined),
    signedIn: computed(() => view.value?.signedIn ?? undefined),
    effort: computed(() => findEffortOption(options.value)),
    message,
    full,
    /** 正在打开线程或改选项。 */
    busy: computed(() => settling.value || state.value === "opening"),
    open: () => open(),
    retry: () => open(true),
    /** 刚从设置里登录或添加了供应商：之前不能用的再试一次。 */
    recheck() {
      if (state.value === "login" || state.value === "noModels" || state.value === "failed") void open(true);
    },
    choose,
    chooseAgain,
    refresh,
    pickModel: (value: string) => setOption(findModelOption, value),
    setEffort: (value: string) => setOption(findEffortOption, value),
    showLogin() {
      seq += 1;
      state.value = "login";
    },
    nativeMode: computed(() => findMode(options.value)),
    async setNativeMode(value: string) {
      const turn = seq;
      if (value === "danger-full-access" && !await confirmDialog.confirm("内核可以直接执行命令与文件写入。", "开启内核完全访问", { type: "warning" }).then(() => true, () => false)) return;
      if (turn === seq) setOption(findMode, value);
    },
    toggleFull,
    ready,
    reject,
  });
}

export type ChatKernel = ReturnType<typeof useChatKernel>;
