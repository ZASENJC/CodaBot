<template>
  <div class="categoryPicker">
    <label>一级分类
      <selectBox :modelValue="primary" ariaLabel="一级分类" @update:modelValue="model = String($event)">
        <selectOption v-if="bill" value="" label="自动分类" />
        <selectOption v-if="bill" value="unclassified" label="待分类" />
        <selectOption v-if="original && !known" :value="model" :label="'保留原分类 · ' + original" />
        <selectOption v-for="row in roots" :key="row.id" :value="row.id" :label="row.name" />
      </selectBox>
    </label>
    <label v-if="children.length">二级分类
      <selectBox v-model="model" ariaLabel="二级分类">
        <selectOption :value="primary" label="仅一级分类" />
        <selectOption v-for="row in children" :key="row.id" :value="row.id"
          :label="row.name + (row.hidden ? '（已隐藏）' : '')" />
      </selectBox>
    </label>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { LifeCategory } from "@coda/contracts/clientPolicy";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";

const props = defineProps<{ categories: LifeCategory[]; direction: string; bill?: boolean; original?: string }>();
const model = defineModel<string>({ required: true });
const roots = computed(() => props.categories.filter(row => !row.parentId && row.kind === props.direction));
const selected = computed(() => props.categories.find(row => row.id === model.value));
const known = computed(() => !!selected.value || !model.value || model.value === "unclassified");
const primary = computed(() => selected.value?.parentId ?? model.value);
const children = computed(() => props.categories.filter(row =>
  row.parentId === primary.value && (!row.hidden || row.id === model.value)));
</script>

<style scoped lang="scss">
.categoryPicker {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 210px), 1fr));
  gap: var(--uiSpace12);

  label {
    display: grid;
    min-width: 0;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
  }
}
</style>
