<template>
  <span class="modelRow">
    <modelIcon :model="icon ?? model.upstreamModelId ?? model.modelId" :size="16" aria-hidden="true" />
    <span class="modelRowText">
      <span class="modelRowName" :title="model.label">
        <span class="modelScrollText"><span v-for="(part, index) in highlightModelText(model.sourceModelLabel || model.label, query)" :key="index" :class="{ modelRowMatch: part.matched }">{{ part.text }}</span></span>
      </span>
      <span v-if="rowHint" class="modelRowHint" :title="fullHint">
        <bdi>{{ rowHint }}</bdi>
        <code v-if="account.code" dir="ltr">{{ compactCode(account.code) }}</code>
      </span>
    </span>
    <slot />
    <span v-if="note" class="modelRowNote">{{ note }}</span>
    <span v-if="tag" class="modelRowTag">{{ tag }}</span>
    <modelRatio :pricing="model.pricing" />
  </span>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { modelIcon } from "@coda/model-icons";
import type { ResolvedAiModel } from "@/stores/settings";
import { highlightModelText } from "@/lib/modelSearch";
import { accountParts, compactCode } from "@/lib/modelSources";
import modelRatio from "./modelRatio.vue";

// 模型列表里的一行：图标、名称、倍率。所有模型选择共用，分组由列表的小标题说明，不写进行里。
const { query = "", model, hint } = defineProps<{
  model: Pick<ResolvedAiModel, "modelId" | "label" | "pricing" | "sourceModelLabel" | "upstreamModelId" | "sourceLabel" | "sourceAccount">;
  /** 图标按这个模型 ID 取，默认用 `model.modelId`。 */
  icon?: string;
  /** 正在搜的字，命中处标出来。 */
  query?: string;
  /** 名称下面一行：搜索结果写所在分组，同组重名写模型 ID。单独一行才不挤名称。 */
  hint?: string;
  /** 行尾的灰字，一两个词，如「视觉」。 */
  note?: string;
  /** 警示标签，如「已下线」。 */
  tag?: string;
}>();
const account = computed(() => accountParts(model.sourceAccount || ""));
const rowHint = computed(() => [model.sourceLabel, account.value.name, hint].filter(Boolean).join(" · "));
const fullHint = computed(() => [model.sourceLabel, model.sourceAccount, hint].filter(Boolean).join(" · "));
</script>

<style scoped lang="scss">
.modelRow {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;
}

.modelRowText {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
}

.modelRowName,
.modelRowHint {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.modelRowMatch {
  color: var(--uiBrandText);
  font-weight: 600;
}

.modelRowHint,
.modelRowNote,
.modelRowTag {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  font-weight: 400;
  line-height: var(--uiLineLabel);
}

.modelRowHint {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;

  bdi {
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }
  code {
    flex: none;
    font-family: var(--uiFontMono);
    font-size: inherit;
    max-width: 45%;
    overflow: hidden;
    text-overflow: ellipsis;
    font-variant-numeric: tabular-nums slashed-zero;
  }
  :global(.selectOption.isHighlighted) & { color: var(--uiTextSecondary); }
}

.modelRowNote,
.modelRowTag {
  flex: none;
}

.modelRowTag {
  color: var(--uiWarningText);
}
</style>
