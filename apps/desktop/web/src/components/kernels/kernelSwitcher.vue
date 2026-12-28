<template>
  <div class="kernelSwitcher" :class="{ compact: iconOnly }">
    <popoverPanel
      v-model:visible="open"
      placement="top-start"
      :offset="10"
      :width="296"
      :popperStyle="{ padding: 'var(--uiSpace8)' }"
      :disabled="disabled"
      panelLabel="选择内核与模型">
      <template #reference>
        <button type="button" class="switcherPill" :class="{ open }" :disabled="disabled" :aria-label="pillLabel" :title="pillLabel">
          <kernelMark v-if="vendor" :kernel="vendor" :size="16" />
          <icon-cpu v-else :size="16" aria-hidden="true" />
          <template v-if="!iconOnly">
            <span class="pillName">{{ pillName }}</span>
            <spinnerIcon v-if="loading" :size="13" />
            <icon-chevron-down v-else class="pillChevron" :size="13" aria-hidden="true" />
          </template>
        </button>
      </template>

      <div class="switcherPanel">
        <div class="kernelTabs" role="radiogroup" aria-label="内核">
          <button
            v-for="item in tabs"
            :key="item.id"
            type="button"
            role="radio"
            class="kernelTab"
            :class="{ idle: item.missing }"
            :aria-checked="item.id === vendor"
            :aria-label="item.missing ? `${item.label}（未就绪）` : item.label"
            :title="item.label"
            @click="pickKernel(item.id)">
            <kernelMark :kernel="item.id" :size="18" />
          </button>
          <span class="kernelTabName">{{ kernelName || "选择内核" }}</span>
        </div>

        <div v-if="loading && !modelOption?.options.length" class="switcherNote" role="status">
          <spinnerIcon :size="14" />
          正在启动 {{ kernelName }}…
        </div>
        <kernelModelList
          v-else-if="vendor && modelOption"
          :key="vendor"
          :option="modelOption"
          :vendor="vendor"
          :router="router"
          :codexLoginNeeded="codexLoginNeeded"
          :loading="loading"
          ariaLabel="模型"
          @pick="pickModel"
          @login="leave(() => emit('login'))"
          @openSettings="panel => leave(() => emit('openSettings', panel))" />
        <p v-else class="switcherNote">暂无可用模型</p>
      </div>
    </popoverPanel>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconChevronDown, IconCpu } from "@tabler/icons-vue";
import { choiceName, chosenModelIssue, findModelOption, groupModelChoices } from "@coda/contracts/acpModels";
import type { AcpConfigOption, AcpRouterStatus, AcpVendor } from "@coda/contracts/harnessAcp";
import { offlineModelHint } from "@coda/contracts/modelCatalog";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { kernelFamilies } from "@/lib/kernelPrefs";
import { useLocalKernels } from "@/lib/localKernels";
import kernelMark from "./kernelMark.vue";
import kernelModelList from "./kernelModelList.vue";

// 选内核与它的模型：胶囊显示内核标志和模型名，弹层上排切内核、下面列它的模型。
const props = defineProps<{
  /** 可以切换的内核，按这个顺序。 */
  families: readonly AcpVendor[];
  vendor: AcpVendor | "";
  options: readonly AcpConfigOption[];
  /** 会话还没打开、拿不到选项时先显示的模型名。 */
  modelLabel?: string;
  router?: AcpRouterStatus;
  /** Codex 自己的账号登录了没有；其他内核不传。 */
  signedIn?: boolean;
  /** 会话已打开、有可用模型。 */
  ready: boolean;
  loading?: boolean;
  disabled?: boolean;
  /** 只露出标志。 */
  compact?: boolean;
}>();
const emit = defineEmits<{
  /** 弹层打开，页面重取模型列表。 */
  open: [];
  pickKernel: [vendor: AcpVendor];
  pickModel: [value: string];
  /** 登录当前内核自己的账号。 */
  login: [];
  openSettings: [panel: "account" | "providers"];
}>();

const open = ref(false);
const { kernels, load } = useLocalKernels(() => open.value);

const labelOf = (id: AcpVendor) => kernelFamilies.find(item => item.id === id)?.label ?? id;
const kernelName = computed(() => (props.vendor ? labelOf(props.vendor) : ""));
const tabs = computed(() => props.families.map(id => ({
  id,
  label: labelOf(id),
  missing: kernels.value.find(item => item.kernel === id)?.available === false,
})));

const modelOption = computed(() => findModelOption(props.options));
const codexLoginNeeded = computed(() => props.vendor === "codex" && props.signedIn === false);
const chosenGone = computed(() => Boolean(props.vendor && modelOption.value
  && chosenModelIssue(modelOption.value, groupModelChoices(modelOption.value, props.router, props.vendor, codexLoginNeeded.value))?.gone));
const modelName = computed(() => {
  if (chosenGone.value) return offlineModelHint;
  const value = modelOption.value?.currentValue;
  return value ? choiceName(modelOption.value!, value).text : props.modelLabel ?? "";
});
// 窄处只留标志；模型失效要主人处理，仍写出来。
const iconOnly = computed(() => props.compact && !chosenGone.value);
const pillName = computed(() => modelName.value || kernelName.value || "选择内核");
const pillLabel = computed(() => (kernelName.value ? [kernelName.value, modelName.value].filter(Boolean).join(" · ") : "选择内核"));

function pickKernel(id: AcpVendor) {
  if (id !== props.vendor) emit("pickKernel", id);
}

function pickModel(value: string) {
  open.value = false;
  if (value !== modelOption.value?.currentValue) emit("pickModel", value);
}

function leave(go: () => void) {
  open.value = false;
  go();
}

watch(open, visible => {
  if (!visible) return;
  void load();
  emit("open");
});
// 换到还不能用的内核：收起弹层，露出对话区里的安装或登录卡。
watch(() => props.loading, loading => {
  if (!loading && !props.ready) open.value = false;
});
</script>

<style scoped lang="scss">
.kernelSwitcher {
  display: flex;
  min-width: 0;
  max-width: 100%;

  :deep(.popoverTrigger) {
    display: flex;
    min-width: 0;
    max-width: 100%;
  }
}

.switcherPill {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  max-width: 100%;
  height: 28px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
  &.open { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.4; cursor: not-allowed; }

  .pillName {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pillChevron {
    flex: none;
    color: var(--uiTextTertiary);
  }

  .compact & {
    justify-content: center;
    width: 28px;
    padding: 0;
  }
}

.switcherPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  max-height: min(60vh, 420px);
}

.kernelTabs {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--uiSpace4);
}

.kernelTab {
  display: grid;
  place-items: center;
  flex: none;
  width: 36px;
  height: 32px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.idle > * { opacity: 0.45; }
  &:hover { background: var(--uiFillSubtle); }
  &[aria-checked="true"] { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
}

.kernelTabName {
  flex: 1;
  min-width: 0;
  padding-right: var(--uiSpace8);
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  text-align: end;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.switcherNote {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4) var(--uiSpace8);
  margin: 0;
  padding: var(--uiSpace4) var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}
</style>
