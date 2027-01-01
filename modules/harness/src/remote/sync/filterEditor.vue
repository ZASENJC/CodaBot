<template>
  <div class="filterEditor">
    <div class="modeRow" role="radiogroup" aria-label="过滤模式">
      <button
        v-for="item in modes"
        :key="item.value"
        type="button"
        role="radio"
        class="modeItem"
        :class="{ active: filter.mode === item.value }"
        :aria-checked="filter.mode === item.value"
        @click="setMode(item.value)">
        <span class="modeTitle">{{ item.title }}</span>
        <span class="modeHint">{{ item.hint }}</span>
      </button>
    </div>
    <checkBox
      v-if="filter.mode === 'gitignore'"
      class="checkRow"
      :modelValue="filter.syncEnv === true"
      @update:modelValue="(on: boolean) => patch({ syncEnv: on })">
      也带上 <code>.env*</code> 环境文件
    </checkBox>
    <p v-if="filter.mode === 'all'" class="warnNote" role="note">连 <code>node_modules</code>、<code>target</code> 这类产物也会带过来，两边系统不同时别选。</p>
    <template v-if="filter.mode === 'custom'">
      <textarea
        :value="rulesText"
        class="rulesArea"
        spellcheck="false"
        placeholder="每行一条规则，.gitignore 语法；! 开头表示强制包含"
        aria-label="自定义规则"
        @input="onRules(($event.target as HTMLTextAreaElement).value)" />
      <ul v-if="problems.length" class="problemList" role="alert">
        <li v-for="item in problems" :key="item.line">第 {{ item.line }} 行：{{ item.message }}</li>
      </ul>
      <p v-else class="fieldHint">规则语法正常。</p>
    </template>
    <p class="fieldHint" title="还有 .coda.json、指到目录外的符号链接、硬链接与设备文件">始终不带 <code>.git/</code>、<code>.coda/</code>、<code>.agent/</code>、<code>.memory/</code>。</p>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { HarnessSyncFilter, HarnessSyncFilterMode } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { ruleProblems } from "./syncFormat";

const props = defineProps<{ modelValue: HarnessSyncFilter }>();
const emit = defineEmits<{ "update:modelValue": [filter: HarnessSyncFilter] }>();

const { components: { checkBox } } = useHost();

const modes: { value: HarnessSyncFilterMode; title: string; hint: string }[] = [
  { value: "gitignore", title: "跟随 .gitignore", hint: "推荐" },
  { value: "all", title: "全部文件", hint: "两边系统相同时" },
  { value: "custom", title: "自定义规则", hint: "精细控制" },
];

const filter = computed(() => props.modelValue);
const rulesText = computed(() => (props.modelValue.rules ?? []).join("\n"));

function patch(next: Partial<HarnessSyncFilter>) {
  emit("update:modelValue", { ...props.modelValue, ...next });
}

function setMode(mode: HarnessSyncFilterMode) {
  if (mode !== props.modelValue.mode) patch({ mode });
}

function onRules(text: string) {
  patch({ rules: text.split("\n") });
}

const problems = computed(() => ruleProblems(props.modelValue.rules));
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.filterEditor {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.modeRow {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: var(--uiSpace6);
}

.modeItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  &.active {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  .modeTitle {
    font-size: var(--uiFontBodySm);
    font-weight: 600;
  }

  .modeHint {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }
}

.filterEditor .checkRow {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}

.warnNote {
  @include noticeBox("Warning");
  margin: 0;
}

.rulesArea {
  @include fieldInput;
  height: 96px;
  padding: var(--uiSpace6) var(--uiSpace10);
  font-family: var(--uiFontMono);
  resize: vertical;
}

.problemList {
  @include noticeBox("Danger");
  margin: 0;
  padding-left: var(--uiSpace20, 20px);
}

.fieldHint {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}
</style>
