<template>
  <vue-flow v-bind="$attrs" :id="flow.id" :minZoom="0.2" :maxZoom="8" :snapGrid="[16, 16]"
    :connectionMode="ConnectionMode.Strict" :selectionMode="SelectionMode.Partial"
    :selectNodesOnDrag="false" :elevateNodesOnSelect="true" :zoomOnDoubleClick="false"
    :deleteKeyCode="null" @connect="connect">
    <template v-for="name in nodeSlots()" #[name]="node">
      <slot :name="name" v-bind="node" />
    </template>
    <div class="canvasDots vue-flow__container" :style="canvasDotsStyle" aria-hidden="true" />
    <slot />
  </vue-flow>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { ConnectionMode, SelectionMode, VueFlow, type Connection, type Edge, type NodeSlots, type VueFlowStore } from "@vue-flow/core";

defineOptions({ inheritAttrs: false });
const props = defineProps<{
  flow: VueFlowStore;
  prepareEdge?: (connection: Connection) => Edge | undefined;
}>();
const emit = defineEmits<{ connected: [] }>();
const slots = defineSlots<NodeSlots & { default?(): unknown }>();
function nodeSlots() {
  return Object.keys(slots).filter((name): name is `node-${string}` => name.startsWith("node-"));
}

function connect(connection: Connection) {
  const edge = props.prepareEdge ? props.prepareEdge(connection) : connection;
  if (!edge) return;
  props.flow.addEdges(edge);
  emit("connected");
}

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
