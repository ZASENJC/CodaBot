<template>
  <vue-flow v-bind="$attrs" :id="controller.flow.id" :minZoom="0.2" :maxZoom="8" :snapGrid="[16, 16]"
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
