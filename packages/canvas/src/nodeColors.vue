<template>
  <div class="nodeColorPalette" role="menu" aria-label="节点颜色" @click.stop @keydown.stop>
    <div class="colorGrid">
      <button
        v-for="swatch in nodeColorOptions"
        :key="swatch.index"
        type="button"
        class="colorDotButton"
        :class="{ active: effectiveColorIndex === swatch.index, manual: manualColorIndex === swatch.index }"
        :style="{ '--dotColor': `var(--uiNode${swatch.index}Mid)` }"
        :title="swatch.label"
        :aria-label="swatch.label"
        :aria-pressed="manualColorIndex === swatch.index"
        @click="emit('select', swatch.index)">
        <icon-check v-if="effectiveColorIndex === swatch.index" :size="12" />
      </button>
    </div>
    <button
      type="button"
      class="resetColorButton"
      :disabled="manualColorIndex === undefined"
      @click="emit('select', undefined)">
      恢复自动颜色
    </button>
  </div>
</template>

<script setup lang="ts">
import { IconCheck } from "@tabler/icons-vue";

defineProps<{ effectiveColorIndex: number; manualColorIndex?: number }>();
const emit = defineEmits<{ select: [index: number | undefined] }>();
const nodeColorOptions = [
  { index: 0, label: "琥珀" },
  { index: 1, label: "黄" },
  { index: 2, label: "黄绿" },
  { index: 3, label: "绿" },
  { index: 4, label: "翠绿" },
  { index: 5, label: "青绿" },
  { index: 6, label: "青" },
  { index: 7, label: "天蓝" },
  { index: 8, label: "蓝" },
  { index: 9, label: "靛" },
  { index: 10, label: "紫" },
  { index: 11, label: "粉" },
] as const;
</script>

<style scoped lang="scss">
.nodeColorPalette {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4);

  .colorGrid {
    display: grid;
    grid-template-columns: repeat(6, 1fr);
    gap: var(--uiSpace6);
  }

  .colorDotButton {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    min-height: 0;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--dotColor);
    color: var(--uiOnNodeSolid);
    cursor: pointer;
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &:focus-visible {
      outline: none;
      transform: scale(1.12);
    }

    &.active {
      box-shadow: 0 0 0 2px var(--uiBgElevated), 0 0 0 3.5px var(--dotColor);
    }
  }

  .resetColorButton {
    width: 100%;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontLabel);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &:focus-visible:not(:disabled) {
      outline: none;
      background: var(--uiFocusPlate);
    }

    &:disabled {
      color: var(--uiTextDisabled);
      cursor: not-allowed;
    }
  }
}
</style>
