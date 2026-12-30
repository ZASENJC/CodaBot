<template>
  <vue-draggable v-model="items" class="referenceList nodrag nopan nowheel" aria-label="输入引用"
    :animation="180" direction="horizontal" ghostClass="referenceGhost" filter=".removeButton"
    :preventOnFilter="false">
    <div v-for="(item, index) in items" :key="JSON.stringify([item.source, item.sourceHandle])" class="referenceEntry">
      <slot :item="item" :index="index" :move="moveReference" />
    </div>
  </vue-draggable>
</template>

<script setup lang="ts" generic="T extends { source: string; sourceHandle?: string | null }">
import { VueDraggable } from "vue-draggable-plus";

const items = defineModel<T[]>({ required: true });
function moveReference(from: number, index: number) {
  const item = items.value[from];
  if (!item || from === index || index < 0 || index >= items.value.length) return;
  const next = [...items.value];
  next.splice(from, 1);
  next.splice(index, 0, item);
  items.value = next;
}
</script>

<style lang="scss" scoped>
.referenceList {
  display: flex;
  flex: 1;
  gap: 8px;
  min-width: 0;
  min-height: 48px;
  overflow-x: auto;
  .referenceEntry {
    flex: none;
    &.referenceGhost { opacity: 0.35; }
  }
}
</style>
