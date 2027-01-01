<template>
  <div class="modelSourceFilter">
    <select v-model="site" aria-label="模型站点" @change="account = ''">
      <option value="">全部来源</option>
      <option v-for="item in sites" :key="item.id" :value="item.id" :disabled="item.unavailable">{{ item.name }}</option>
    </select>
    <select v-if="accounts.length" v-model="account" aria-label="站点账号" :title="accounts.find(item => item.id === account)?.name">
      <option value="">全部账号</option>
      <option v-for="item in accounts" :key="item.id" :value="item.id" :disabled="item.unavailable">{{ item.name }}</option>
    </select>
  </div>
</template>

<script setup lang="ts">
import type { SourceOption } from "@/lib/modelSources";

defineProps<{ sites: SourceOption[]; accounts: SourceOption[] }>();
const site = defineModel<string>("site", { required: true });
const account = defineModel<string>("account", { required: true });
</script>

<style scoped lang="scss">
.modelSourceFilter {
  display: flex;
  gap: var(--uiSpace6);
  padding: var(--uiSpace6);
  select {
    flex: 1 1 0;
    min-width: 0;
    padding: var(--uiSpace6) var(--uiSpace8);
    color: var(--uiTextPrimary);
    background-color: var(--uiFillDefault);
    font-family: inherit;
    font-size: var(--uiFontBodySm);
    border-radius: var(--uiRadiusSm);
    text-overflow: ellipsis;
    border: none;
    cursor: pointer;

    &:last-child { flex-grow: 1.45; }
    &:focus-visible { outline: 2px solid var(--uiBrand); }
  }
}
</style>
