<template>
  <span v-if="ratio" class="modelRatio" :aria-label="ratio.aria">
    <s v-if="ratio.original" aria-hidden="true">{{ ratio.original }}</s>
    <span :class="{ isDiscounted: ratio.original }" aria-hidden="true">{{ ratio.current }}</span>
  </span>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { modelRatio } from "@coda/contracts/modelCatalog";

// 模型所在分组的倍率，打折时原倍率划线写在前面。没有倍率时不占位。
const { pricing } = defineProps<{ pricing?: Parameters<typeof modelRatio>[0] }>();
const ratio = computed(() => modelRatio(pricing));
</script>

<style scoped lang="scss">
.modelRatio {
  display: inline-flex;
  flex: none;
  align-items: baseline;
  gap: var(--uiSpace4);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 400;
  line-height: var(--uiLineCaption);
  font-variant-numeric: tabular-nums;

  .isDiscounted {
    color: var(--uiSuccessText);
    font-weight: 500;
  }
}
</style>
