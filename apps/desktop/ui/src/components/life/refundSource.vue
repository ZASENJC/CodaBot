<template>
  <section class="refundSource">
    <span>关联时，退款和原支出都须设为「不重复」。退款的分类和子钱包随原支出更新。</span>
    <div class="row">
      <actionButton variant="secondary" :disabled="repeating" :aria-expanded="open && !repeating" @click="open = !open">
        {{ sourceId ? "更换原支出" : "关联原支出" }}
      </actionButton>
      <span v-if="sourceId">{{ selected && selected.id === sourceId ? description(selected) : "已关联原支出" }}</span>
      <actionButton v-if="sourceId" @click="choose()">解除关联</actionButton>
    </div>
    <template v-if="open && !repeating">
      <div class="row">
        <label>搜索原支出<textInput v-model="query" :disabled="loading" clearable @keydown.enter.prevent="search(0)" /></label>
        <actionButton :loading="loading" @click="search(0)">查找支出</actionButton>
      </div>
      <div v-for="row in expenses" :key="row.id" class="row">
        <span>{{ description(row) }}</span>
        <actionButton :disabled="loading" @click="choose(row)">关联</actionButton>
      </div>
      <div v-if="result && result.total > limit" class="row">
        <actionButton :disabled="loading || !offset" @click="search(offset - limit)">上一页</actionButton>
        <actionButton :disabled="loading || offset + limit >= result.total" @click="search(offset + limit)">下一页</actionButton>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type { LifeCategory, LifeEntry, LifeResult } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import textInput from "@coda/ui/textInput";
import { billCategoryLabel, cycles, lifeError, lifeRequest, momentLabel, money } from "./records";

const props = defineProps<{ sourceId?: string; repeating: boolean; categories: LifeCategory[] }>();
const emit = defineEmits<{ select: [row?: LifeEntry] }>();
const selected = ref<LifeEntry>();
const open = ref(false);
const query = ref("");
const offset = ref(0);
const result = ref<LifeResult>();
const limit = 10;
const loading = ref(false);
const expenses = computed(() => result.value?.items.filter(row => row.id && !row.pending && !row.conflict && !row.cycle));
watch(() => props.sourceId, async id => {
  selected.value = expenses.value?.find(row => row.id === id);
  if (!id || selected.value) return;
  try {
    const data = await lifeRequest({ action: "list", kind: "expense", query: id, limit });
    if (props.sourceId === id) selected.value = data.items.find(row => row.id === id && !row.pending && !row.conflict);
  } catch (error) { lifeError(error); }
}, { immediate: true });
function description(row: LifeEntry) {
  return [row.title, money(row.cents ?? 0), momentLabel(row.at), billCategoryLabel(row, props.categories),
    row.cycle && cycles[row.cycle]].filter(Boolean).join(" · ");
}
async function search(start: number) {
  if (loading.value) return;
  loading.value = true;
  try {
    result.value = await lifeRequest({ action: "list", kind: "expense", pending: false, query: query.value, limit, offset: start });
    offset.value = start;
  } catch (error) { lifeError(error); }
  finally { loading.value = false; }
}
watch(open, value => { if (value) void search(0); });
function choose(row?: LifeEntry) {
  emit("select", row);
  open.value = false;
}
</script>

<style scoped lang="scss">
.refundSource {
  display: grid;
  gap: var(--uiSpace8);
  .row {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    flex-wrap: wrap;
    span, label {
      flex: 1 1 180px;
      overflow-wrap: anywhere;
    }
    label { display: grid; gap: var(--uiSpace6); min-width: 0; }
  }
}
</style>
