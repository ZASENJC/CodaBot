import axios from "axios";
import { autoModels, isLinkedModel } from "@coda/contracts/modelCatalog";
import { computed, defineAsyncComponent } from "vue";
import { isNavigationFailure } from "vue-router";
import type { ScienceHost, ScienceModelOption } from "@coda/science";
import router from "@/router";
import scienceMark from "@/components/bot/scienceMark.vue";
import userMenu from "@/components/bot/userMenu.vue";
import { botLastModel } from "@/components/bot/botState";
import settingsPanel from "@/components/settings/index.vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import memoryPanel from "@/components/memory/memoryPanel.vue";
import kernelChooser from "@/components/kernels/kernelChooser.vue";
import kernelEffort from "@/components/kernels/kernelEffort.vue";
import kernelMark from "@/components/kernels/kernelMark.vue";
import kernelSetup from "@/components/kernels/kernelSetup.vue";
import kernelSwitcher from "@/components/kernels/kernelSwitcher.vue";
import modelSelect from "@/components/modelSelect.vue";
import actionButton from "@coda/ui/actionButton";
import composerLight from "@coda/bot-ui/composerLight";
import imageGenCard from "@coda/bot-ui/imageGenCard";
import thinkingOrb from "@coda/ui/thinkingOrb";
import spinnerIcon from "@coda/ui/spinnerIcon";
import trajectoryGraph from "@/components/ui/trajectoryGraph/trajectoryGraph.vue";
import modalDialog from "@coda/ui/modalDialog";
import selectBox from "@coda/ui/selectBox";
import selectGroup from "@coda/ui/selectGroup";
import selectOption from "@coda/ui/selectOption";
import textInput from "@coda/ui/textInput";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { changeTheme, darkTheme, ensureAiModelsLoaded, modelChoices, resolveModelChoice, saveSettings, settings, supportsVision } from "@/stores/settings";
import { hostCapabilities } from "@/lib/host";
import { isStandaloneApp } from "@/lib/appProduct";
import { isDesktop, isLinuxWindow, isRemoteConnection } from "@/lib/platform";
import { writeClipboardText } from "@/lib/clipboard";
import { paneContext, paneNarrowScreen } from "@/lib/paneContext";
import { appMode, harnessAvailable, pendingHarnessDirectory, pendingScienceDirectory } from "@/lib/appMode";
import { appShortcutHintFor } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import { registerScienceLeaveGuard, staysOnScreen } from "@/lib/modeRoute";
import { acquireLease, clientId, confirmLeaseAfterRejection, releaseLease } from "@/lib/projectLease";
import { ensureDocEditors, registerDocTiptapLoader } from "@/lib/docHost";
import { ensureElementPlus } from "@/lib/elementPlus";
import { kernelPrefs, rememberScienceKernel } from "@/lib/kernelPrefs";
import { usableKernels } from "@/lib/localKernels";
import { loadScienceModule } from "@/lib/scienceSource";

async function selectDirectory(): Promise<string | null> {
  try {
    if (isDesktop && !isRemoteConnection) {
      const { data } = await axios.post<{ data: { directory: string | null } }>(
        "/api/desktop/selectDirectory",
        null,
        { headers: { "x-coda-desktop": "1" } },
      );
      return data.data.directory ?? null;
    }
    const { data } = await axios.post<{ code: number; data: { native: boolean; directory: string | null } }>(
      "/api/workspaces/selectDirectory",
      null,
      { headers: { "x-coda-workspace": "1" } },
    );
    return data.data.native ? (data.data.directory ?? null) : null;
  } catch (error) {
    toast.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开文件夹选择器，请重试"
      : error instanceof Error ? error.message : "无法打开文件夹选择器，请重试");
    return null;
  }
}

async function openInHarness(directory: string) {
  if (!harnessAvailable.value) {
    toast.warning("Coda Harness 已关闭或尚未下载，可在「设置 → 模块」中开启或下载");
    return;
  }
  pendingHarnessDirectory.value = directory;
  try {
    const failure = await router.push("/harness");
    if (isNavigationFailure(failure) && pendingHarnessDirectory.value === directory) {
      pendingHarnessDirectory.value = undefined;
    }
  } catch (error) {
    if (pendingHarnessDirectory.value === directory) pendingHarnessDirectory.value = undefined;
    toast.error(error instanceof Error ? error.message : "无法在 Harness 中打开工作区");
  }
}

// Coda for Science（@coda/science）只经这里接入：宿主在加载前注入 ScienceHost，路由只经 loadScience() 取用其公开入口。
function createScienceHost(): ScienceHost {
  const availableModels = computed<ScienceModelOption[]>(() =>
    modelChoices.value.map(model => ({
      id: model.modelId,
      label: model.label,
      vendor: model.vendor,
      providerLabel: model.providerLabel,
      category: model.category,
      categoryOrder: model.categoryOrder,
      group: model.group,
      customProviderId: model.customProviderId,
      isPrimary: model.isPrimary,
      upstreamModelId: model.upstreamModelId,
      supportsVision: supportsVision(model),
      thinkingLevels: model.reasoningLevels,
    })),
  );
  const defaultModelId = computed(() => {
    const last = botLastModel.value?.modelId;
    if (last) {
      if (!modelChoices.value.length) return last;
      const resolved = resolveModelChoice(last, modelChoices.value);
      if (resolved) return resolved.modelId;
      // 关联账号的模型用不了时原样留着，由主人重选：换成别的就改由另一个账号付费。
      if (isLinkedModel(last)) return last;
    }
    return autoModels(modelChoices.value)[0]?.modelId ?? "";
  });
  const defaultThinkingLevel = computed(() => botLastModel.value?.thinkingLevel || undefined);

  return {
    settings,
    saveSettings,
    availableModels,
    ensureModelsLoaded: ensureAiModelsLoaded,
    defaultModelId,
    defaultThinkingLevel,
    kernelPrefs,
    rememberKernel: rememberScienceKernel,
    usableKernels,
    darkTheme,
    changeTheme,
    hostCapabilities,
    isStandaloneApp,
    harnessAvailable,
    narrowScreen: paneNarrowScreen("science"),
    pane: paneContext("science"),
    appMode,
    useMenuCommand,
    appShortcutHint: appShortcutHintFor,
    selectDirectory,
    writeClipboardText: isLinuxWindow ? writeClipboardText : undefined,
    clientId,
    confirmLeaseAfterRejection,
    // Science 的占用单独一个槽位，分屏时可与画布工作台同时持有。
    acquireLease: (directory, ask) => acquireLease(directory, ask, "science"),
    releaseLease: () => releaseLease("science"),
    staysOnScreen,
    exitToBot: () => { void router.push("/coda"); },
    openInHarness: directory => { void openInHarness(directory); },
    toast,
    confirmDialog,
    registerLeaveGuard: registerScienceLeaveGuard,
    pendingDirectory: pendingScienceDirectory,
    components: {
      userMenu,
      settings: settingsPanel,
      messageMarkdown,
      memoryPanel,
      kernelMark,
      kernelSwitcher,
      kernelEffort,
      kernelChooser,
      kernelSetup,
      actionButton,
      modalDialog,
      selectBox,
      selectGroup,
      selectOption,
      modelSelect,
      textInput,
      glowField: composerLight,
      thinkingOrb,
      imageGenCard,
      imageEditor: defineAsyncComponent(() => import("@/components/ui/imageEditor/index.vue")),
      spinnerIcon,
      scienceMark,
      trajectoryGraph,
    },
  };
}

let host: ScienceHost | undefined;
let loading: Promise<Awaited<ReturnType<typeof loadScienceModule>>> | undefined;

export function loadScience() {
  ensureAiModelsLoaded();
  return loading ??= Promise.all([
    ensureElementPlus(),
    ensureDocEditors().catch(() => undefined),
    loadScienceModule(),
  ])
    .then(([, , science]) => {
      science.installScience(host ??= createScienceHost());
      if (typeof science.loadDocTiptap === "function") {
        registerDocTiptapLoader(() => science.loadDocTiptap());
      }
      return science;
    })
    .catch(error => {
      loading = undefined;
      throw error;
    });
}
