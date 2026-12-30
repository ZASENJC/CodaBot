<template>
  <referenceList v-model="items" v-slot="{ item, index, move }">
    <referenceCard
      :item="item"
      :index="index + 1"
      @move="to => move(index, to)"
      @preview="url => emit('preview', item, url)"
      @duration="seconds => emit('duration', item, seconds)"
      @remove="emit('remove', item)" />
  </referenceList>
</template>

<script setup lang="ts">
import referenceList from "@coda/canvas/referenceList";
import type { NodeInputValue } from "@coda/nodes-scaffold/values";
import referenceCard from "./referenceCard.vue";

const items = defineModel<NodeInputValue[]>({ required: true });
const emit = defineEmits<{ remove: [item: NodeInputValue]; preview: [item: NodeInputValue, url: string]; duration: [item: NodeInputValue, seconds: number] }>();
</script>
