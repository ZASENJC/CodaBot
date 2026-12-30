<template>
  <vue-flow class="canvasSurface" v-bind="$attrs" :id="controller.flow.id" :minZoom="0.2" :maxZoom="8" :snapGrid="[16, 16]"
    :connectionMode="ConnectionMode.Strict" :selectionMode="SelectionMode.Partial"
    :selectNodesOnDrag="false" :elevateNodesOnSelect="true" :zoomOnDoubleClick="false"
    :deleteKeyCode="null" @connect="controller.connect">
    <template v-for="name in nodeSlots()" #[name]="node">
      <slot :name="name" v-bind="node" />
    </template>
    <canvasGrid :flow="controller.flow" />
    <slot />
  </vue-flow>
</template>

<script setup lang="ts">
import canvasGrid from "./canvasGrid.vue";
import { ConnectionMode, SelectionMode, VueFlow, type NodeSlots } from "@vue-flow/core";
import type { CanvasController } from "./host";

defineOptions({ inheritAttrs: false });
defineProps<{ controller: CanvasController }>();
const slots = defineSlots<NodeSlots & { default?(): unknown }>();
function nodeSlots() {
  return Object.keys(slots).filter((name): name is `node-${string}` => name.startsWith("node-"));
}
</script>

<style scoped lang="scss">
.canvasSurface {
  @for $i from 0 through 11 {
    :deep(.vue-flow__edge.edgeColor#{$i}) {
      --edgeSourceColor: var(--uiNode#{$i}Mid);
    }
  }

  :deep(.vue-flow__edge .vue-flow__edge-path) {
    stroke: var(--edgeSourceColor, var(--uiBorderControl));
    stroke-width: 1.5px;
    transition: stroke-width var(--uiDurationFast) var(--uiEaseStandard);
  }

  [data-edge-mode="custom"] & :deep(.vue-flow__edge .vue-flow__edge-path) {
    stroke: var(--canvasEdgeColor);
  }

  [data-edge-mode="none"] & :deep(.vue-flow__edge .vue-flow__edge-path) {
    stroke: var(--uiBorderControl);
  }

  :deep(.vue-flow__edge.selected .vue-flow__edge-path),
  :deep(.vue-flow__edge:hover .vue-flow__edge-path),
  :deep(.vue-flow__edge.edgeNodeActive .vue-flow__edge-path) {
    stroke-width: 2.5px;
  }

  :deep(.vue-flow__edge.animated .vue-flow__edge-path) {
    stroke-dasharray: 6 6;
  }

  :deep(.vue-flow__connection-path) {
    stroke: var(--uiBrand);
    stroke-width: 1.5px;
    stroke-dasharray: 4 4;
  }

  :deep(.vue-flow__selection) {
    border: 1px solid var(--uiBrand);
    border-radius: var(--uiRadiusSm);
    background: color-mix(in oklch, var(--uiBrand) 6%, transparent);
  }

  :deep(.vue-flow__nodesselection-rect) {
    box-sizing: content-box;
    padding: 8px;
    margin: -8px;
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: transparent;
  }
}
</style>
