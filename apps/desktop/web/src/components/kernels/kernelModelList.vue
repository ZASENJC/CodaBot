<template>
  <div class="kernelModelList">
    <label v-if="total > 10 || query" class="modelSearch">
      <icon-search :size="14" aria-hidden="true" />
      <input v-model="query" type="search" placeholder="搜索模型" aria-label="搜索模型" autocomplete="off" spellcheck="false" />
    </label>
    <div class="modelScroll" role="radiogroup" :aria-label="ariaLabel" :aria-busy="loading">
      <section v-for="(section, index) in shown" :key="section.key" class="modelSection" :class="{ blocked: section.block }">
        <span v-if="newSource(index)" class="sourceTitle">{{ section.title }}</span>
        <span v-if="section.caption" class="groupTitle" :title="section.caption">{{ section.caption }}</span>
        <button
          v-for="row in section.rows"
          :key="row.choice.value"
          type="button"
          role="radio"
          class="modelItem"
          :aria-checked="row.choice.value === option.currentValue"
          :aria-disabled="row.stale || Boolean(section.block) || undefined"
          :title="section.key.startsWith('own') ? row.choice.description : undefined"
          @click="pick(row, section)">
          <modelRow
            :model="{ modelId: row.choice.value, label: row.choice.name, pricing: pricingOf(row.choice.value) }"
            :icon="iconFor(row.choice.value)"
            :query="query"
            :hint="nameOf(row.choice.value).id"
            :tag="row.stale && !section.block ? offlineModelTag : ''" />
          <icon-check v-if="row.choice.value === option.currentValue" class="modelCheck" :size="15" aria-hidden="true" />
        </button>
        <p v-if="section.block" class="modelNote">
          <span>{{ section.block.reason }}</span>
          <button v-if="section.block.action" type="button" class="blockAction" @click="resolveBlock(section.block.action)">
            {{ blockActions[section.block.action] }}
          </button>
        </p>
      </section>
      <p v-if="!shown.length" class="modelNote">{{ query.trim() ? "没有匹配的模型" : "暂无可用模型" }}</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconCheck, IconSearch } from "@tabler/icons-vue";
import { createChoiceNamer, groupModelChoices, modelIconName, parseModelValue, type ModelBlock, type ModelRow, type ModelSection } from "@coda/contracts/acpModels";
import type { AcpConfigOption, AcpRouterStatus, LocalAcpVendor } from "@coda/contracts/harnessAcp";
import { offlineModelTag } from "@coda/contracts/modelCatalog";
import { scoreModelMatch } from "@/lib/modelSearch";
import { modelChoices } from "@/stores/settings";
import modelRow from "../modelRow.vue";

// 外部内核的模型列表，Harness 与 Science 的弹层共用：先分来源（Coda 账号、自定义供应商、内核自带），来源里再按分组列。
const props = defineProps<{
  option: AcpConfigOption;
  vendor?: LocalAcpVendor;
  iconFor?: (value: string) => string;
  showSource?: boolean;
  router?: AcpRouterStatus;
  /** Codex 自己的账号还没登录：它自带的模型置灰，并给登录入口。 */
  codexLoginNeeded?: boolean;
  /** 正在重取列表。 */
  loading?: boolean;
  ariaLabel: string;
}>();
const emit = defineEmits<{
  pick: [value: string];
  /** 登录当前内核自己的账号。 */
  login: [];
  openSettings: [panel: "account" | "providers"];
}>();

const blockActions: Record<NonNullable<ModelBlock["action"]>, string> = {
  login: "登录 Coda 账号",
  providers: "去设置添加",
  loginCodex: "使用 ChatGPT 登录",
};

const query = ref("");
const iconFor = (value: string) => props.iconFor?.(value) ?? modelIconName(value);
const sections = computed<ModelSection[]>(() => {
  if (props.vendor) return groupModelChoices(props.option, props.router, props.vendor, props.codexLoginNeeded);
  // 远程终端只提供当前内核自己的选项。
  return props.option.options.length
    ? [{ key: "own", title: "", rows: props.option.options.map(choice => ({ choice, stale: false })) }]
    : [];
});
const nameOf = computed(() => createChoiceNamer(props.option));
const total = computed(() => sections.value.reduce((sum, section) => sum + section.rows.length, 0));
const shown = computed(() => {
  if (!query.value.trim()) return sections.value;
  const matches = (section: ModelSection) => ({ choice }: ModelRow) =>
    scoreModelMatch({ modelId: modelIconName(choice.value), label: choice.name }, `${section.caption ?? ""} ${section.title}`, query.value) > 0;
  return sections.value.map(section => ({ ...section, rows: section.rows.filter(matches(section)) })).filter(section => section.rows.length);
});
/** 只有一个来源时不写来源标题。 */
const severalSources = computed(() => new Set(sections.value.map(section => section.title)).size > 1);
const newSource = (index: number) => (props.showSource || severalSources.value) && shown.value[index - 1]?.title !== shown.value[index]?.title;

// 倍率只在账号目录里有，内核给的选项不带。
const pricing = computed(() => new Map(modelChoices.value.map(model => [model.modelId, model.pricing])));
const pricingOf = (value: string) => {
  const parsed = parseModelValue(value);
  return parsed?.route === "coda" ? pricing.value.get(parsed.model) : undefined;
};

function pick(row: ModelRow, section: ModelSection) {
  if (!row.stale && !section.block) emit("pick", row.choice.value);
}

function resolveBlock(action: NonNullable<ModelBlock["action"]>) {
  if (action === "loginCodex") emit("login");
  else emit("openSettings", action === "login" ? "account" : "providers");
}
</script>

<style scoped lang="scss">
.kernelModelList {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-height: 0;
  max-height: min(60vh, 440px);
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

.modelScroll {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-height: 0;
  overflow-y: auto;
}

.modelSection {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: var(--uiSpace2);

  &.blocked .sourceTitle { opacity: 0.5; }
}

.sourceTitle,
.groupTitle {
  padding: 0 var(--uiSpace8);
  overflow: hidden;
  font-size: var(--uiFontCaption);
  font-weight: 500;
  line-height: 24px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

// 来源比分组重一级。
.sourceTitle {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
}

.groupTitle { color: var(--uiTextTertiary); }

.modelItem {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 32px;
  padding: var(--uiSpace4) var(--uiSpace8);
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
    color: var(--uiTextDisabled);
    cursor: default;
  }
}

.modelCheck { flex: none; }

.modelNote {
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
