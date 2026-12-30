<template>
  <div class="canvasDots vue-flow__container" :style="canvasDotsStyle" aria-hidden="true" />
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { VueFlowStore } from "@vue-flow/core";

const props = defineProps<{ flow: VueFlowStore }>();
// CSS 点阵随视口移动，避免缩放时重绘整窗 SVG。
const canvasDotsStyle = computed(() => {
  const { x, y, zoom } = props.flow.viewport.value;
  const gap = Math.max(1, 20 * zoom);
  const radius = Math.max(0.5, 0.5 * zoom);
  return {
    backgroundImage: `radial-gradient(circle, var(--uiCanvasDot) ${radius.toFixed(2)}px, transparent ${(radius + 0.35).toFixed(2)}px)`,
    backgroundSize: `${gap.toFixed(2)}px ${gap.toFixed(2)}px`,
    backgroundPosition: `${(x % gap).toFixed(2)}px ${(y % gap).toFixed(2)}px`,
  };
});
</script>

<style scoped>
.canvasDots {
  z-index: 0;
  pointer-events: none;
}
</style>
