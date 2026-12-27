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

        <label v-if="total > 10" class="modelSearch">
          <icon-search :size="14" aria-hidden="true" />
          <input v-model="query" type="search" placeholder="搜索模型" aria-label="搜索模型" autocomplete="off" spellcheck="false" />
        </label>

        <div v-if="loading && !total" class="switcherNote" role="status">
          <spinnerIcon :size="14" />
          正在启动 {{ kernelName }}…
        </div>
        <div v-else class="modelList" role="radiogroup" aria-label="模型" :aria-busy="loading">
          <section v-for="(section, index) in sections" :key="section.key" class="modelSection" :class="{ blocked: section.block }">
            <span v-if="showTitle(index)" class="sectionTitle">{{ section.title }}</span>
            <button
              v-for="row in section.rows"
              :key="row.choice.value"
              type="button"
              role="radio"
              class="modelRow"
              :aria-checked="row.choice.value === modelOption?.currentValue"
              :aria-disabled="row.stale || Boolean(section.block) || undefined"
              :title="row.choice.description || row.choice.name"
              @click="pickModel(row, section)">
              <modelIcon :model="modelIconName(row.choice.value)" :size="16" />
              <span class="modelName">{{ row.choice.name }}</span>
              <span v-if="row.stale" class="modelStale">不可用</span>
              <icon-check v-if="row.choice.value === modelOption?.currentValue" class="modelCheck" :size="15" aria-hidden="true" />
            </button>
            <p v-if="section.block" class="sectionBlock">
              <span>{{ section.block.reason }}</span>
              <button v-if="section.block.action" type="button" class="blockAction" @click="resolveBlock(section.block.action)">
                {{ blockActions[section.block.action] }}
              </button>
            </p>
          </section>
          <p v-if="!sections.length" class="switcherNote">{{ query.trim() ? "没有匹配的模型" : "暂无可用模型" }}</p>
        </div>
      </div>
    </popoverPanel>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconCheck, IconChevronDown, IconCpu, IconSearch } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import { findModelOption, groupModelChoices, modelIconName, type ModelBlock, type ModelRow, type ModelSection } from "@coda/contracts/acpModels";
import type { AcpConfigOption, AcpRouterStatus, AcpVendor } from "@coda/contracts/harnessAcp";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { kernelFamilies } from "@/lib/kernelPrefs";
import { useLocalKernels } from "@/lib/localKernels";
import kernelMark from "./kernelMark.vue";

// 选内核与它的模型：胶囊显示内核标志和模型名，弹层上排切内核、下面按来源列模型。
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

const blockActions: Record<NonNullable<ModelBlock["action"]>, string> = {
  login: "登录 Coda 账号",
  providers: "去设置添加",
  loginCodex: "使用 ChatGPT 登录",
};

const open = ref(false);
const query = ref("");
const { kernels, load } = useLocalKernels(() => open.value);

const labelOf = (id: AcpVendor) => kernelFamilies.find(item => item.id === id)?.label ?? id;
const kernelName = computed(() => (props.vendor ? labelOf(props.vendor) : ""));
const tabs = computed(() => props.families.map(id => ({
  id,
  label: labelOf(id),
  missing: kernels.value.find(item => item.kernel === id)?.available === false,
})));

const modelOption = computed(() => findModelOption(props.options));
const chosenGone = computed(() => allSections.value.some(section => !section.block
  && section.rows.some(row => row.stale && row.choice.value === modelOption.value?.currentValue)));
const modelName = computed(() => {
  // 已不在目录里的模型只剩内部编号，不当名字显示。
  if (chosenGone.value) return "模型不可用";
  return modelOption.value?.options.find(choice => choice.value === modelOption.value?.currentValue)?.name ?? props.modelLabel ?? "";
});
// 窄处只留标志；模型失效要主人处理，仍写出来。
const iconOnly = computed(() => props.compact && !chosenGone.value);
const pillName = computed(() => modelName.value || kernelName.value || "选择内核");
const pillLabel = computed(() => (kernelName.value ? [kernelName.value, modelName.value].filter(Boolean).join(" · ") : "选择内核"));

const allSections = computed<ModelSection[]>(() => (props.vendor && modelOption.value
  ? groupModelChoices(modelOption.value, props.router, props.vendor, props.vendor === "codex" && props.signedIn === false)
  : []));
const total = computed(() => allSections.value.reduce((sum, section) => sum + section.rows.length, 0));
const sections = computed(() => {
  const text = query.value.trim().toLowerCase();
  if (!text) return allSections.value;
  return allSections.value
    .map(section => ({ ...section, rows: section.rows.filter(row => row.choice.name.toLowerCase().includes(text)) }))
    .filter(section => section.rows.length);
});

// 自带模型按内核的分组分成几个分区，共用一个标题；只有一个来源时不必写。
function showTitle(index: number) {
  return sections.value.length > 1 && sections.value[index - 1]?.title !== sections.value[index]?.title;
}

function pickKernel(id: AcpVendor) {
  query.value = "";
  if (id !== props.vendor) emit("pickKernel", id);
}

function pickModel(row: ModelRow, section: ModelSection) {
  if (row.stale || section.block) return;
  open.value = false;
  if (row.choice.value !== modelOption.value?.currentValue) emit("pickModel", row.choice.value);
}

function resolveBlock(action: NonNullable<ModelBlock["action"]>) {
  open.value = false;
  if (action === "loginCodex") emit("login");
  else emit("openSettings", action === "login" ? "account" : "providers");
}

watch(open, visible => {
  query.value = "";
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

.modelSearch {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace10);
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
  color: var(--uiTextTertiary);

  &:focus-within { background: var(--uiInputFocusBg); }

  input {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
  }
}

.modelList {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-height: 0;
  overflow-y: auto;
}

.modelSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.sectionTitle {
  padding: 0 var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
  line-height: 24px;
}

.modelRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 32px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: start;
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); }
  &[aria-checked="true"] { background: var(--uiFillDefault); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }

  &[aria-disabled="true"] {
    background: transparent;
    cursor: default;

    > :not(.modelStale) { opacity: 0.5; }
  }
}

.modelName {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.modelStale {
  flex: none;
  color: var(--uiWarningText);
  font-size: var(--uiFontCaption);
}

.modelCheck {
  flex: none;
}

.sectionBlock,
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

.blockAction {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--uiBrandText);
  font: inherit;
  cursor: pointer;

  &:hover { color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; border-radius: var(--uiRadiusSm); background: var(--uiFocusPlate); }
}
</style>
