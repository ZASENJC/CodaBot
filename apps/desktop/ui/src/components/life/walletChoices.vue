<template>
  <section class="walletChoices">
    <div class="row">
      <actionButton variant="secondary" size="medium" :aria-expanded="expanded" @click="expanded = !expanded">
        同步到子钱包{{ expanded && !loading && !error ? " · " + rows.length : "" }}
      </actionButton>
      <span v-if="entry.refundOf">退款跟随原支出</span>
      <span v-else-if="choices.length">已调整 {{ choices.length }} 个钱包</span>
      <actionButton v-if="expanded" :loading="loading" @click="load">刷新匹配</actionButton>
    </div>
    <template v-if="expanded">
      <span v-if="error" role="alert">{{ error }}</span>
      <div v-if="stale" class="row" role="alert">
        <span>已选择的钱包有变化，请重新核对归属。</span>
        <actionButton variant="secondary" @click="choices = []">放弃本次归属调整</actionButton>
      </div>
      <div v-for="row in rows" :key="row.walletId" class="row">
        <div class="summary">
          <strong>{{ row.name }}</strong>
          <span>{{ row.reason }}</span>
        </div>
        <segmentedRadio v-if="!entry.refundOf" :modelValue="row.choice" :options="options"
          :disabled="loading || stale" :aria-label="row.name + '的归属'" @change="choose(row, $event)" />
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { LifeEntry, LifeWalletChoice, LifeWalletMatch } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import segmentedRadio from "@coda/ui/segmentedRadio";
import { lifeRequest, listWallets, type SavedWallet } from "./records";

const props = defineProps<{ entry: LifeEntry }>();
const choices = defineModel<LifeWalletChoice[]>({ required: true });
const expanded = ref(choices.value.length > 0);
const options = [
  { label: "跟随规则", value: "auto" }, { label: "加入", value: "include" }, { label: "排除", value: "exclude" },
];
const matches = ref<(LifeWalletMatch & { name: string })[]>([]);
const automatic = ref<LifeWalletMatch[]>([]);
const loading = ref(false);
const error = ref("");
const stale = computed(() => !loading.value && choices.value.some(choice =>
  !matches.value.some(row => row.walletId === choice.walletId && row.revision === choice.revision)));
const rows = computed(() => matches.value.map(match => {
  const choice = choices.value.find(row => row.walletId === match.walletId)?.choice ?? match.choice;
  const rule = match.choice === "auto" ? match : automatic.value.find(row => row.walletId === match.walletId) ?? match;
  const reason = choice === "auto" ? (rule.included ? "自动加入 · " : "未加入 · ") + rule.reason
    : choice === "include" ? "手动加入" : "手动排除";
  return { ...match, choice, reason: props.entry.refundOf ? match.reason : reason };
}));

function choose(row: LifeWalletChoice, choice: string) {
  const changed = choices.value.filter(item => item.walletId !== row.walletId);
  if (choice !== matches.value.find(item => item.walletId === row.walletId)?.choice) {
    changed.push({ walletId: row.walletId, revision: row.revision, choice });
  }
  choices.value = changed;
}

let sequence = 0;
let timer: number | undefined;
let wallets = new Map<string, SavedWallet>();
function outdated(match: LifeWalletMatch) {
  return wallets.get(match.walletId)?.revision !== match.revision;
}
async function load() {
  window.clearTimeout(timer);
  const current = ++sequence;
  loading.value = true;
  error.value = "";
  try {
    const item = props.entry;
    const result = await lifeRequest({ action: "walletMatch", items: [item] });
    if (current !== sequence) return;
    const saved = result.walletMatches ?? [];
    if (saved.some(outdated)) {
      const list = await listWallets();
      if (current !== sequence) return;
      wallets = new Map(list.map(wallet => [wallet.id, wallet]));
    }
    // 手动归属优先。另用同一笔的未关联草稿预览恢复跟随规则后的结果。
    let rules: LifeWalletMatch[] = [];
    const previewAuto = item.id && !item.refundOf && saved.some(row => row.choice !== "auto");
    if (previewAuto) {
      const draft = { ...item, id: undefined, revision: undefined };
      const preview = await lifeRequest({ action: "walletMatch", items: [draft] });
      if (current !== sequence) return;
      rules = preview.walletMatches ?? [];
    }
    if (saved.some(outdated) || rules.some(outdated) || (previewAuto && rules.length !== saved.length)) {
      throw new Error("子钱包已变化，请刷新匹配");
    }
    automatic.value = rules;
    matches.value = saved.map(row => ({ ...row, name: wallets.get(row.walletId)?.name ?? "" }));
  } catch (e) {
    if (current !== sequence) return;
    matches.value = [];
    error.value = e instanceof Error ? e.message : "无法读取子钱包匹配结果";
  } finally {
    if (current === sequence) loading.value = false;
  }
}
watch([expanded, () => props.entry], () => {
  ++sequence;
  window.clearTimeout(timer);
  if (!expanded.value) return;
  loading.value = true;
  timer = window.setTimeout(load, 200);
}, { immediate: true });
onBeforeUnmount(() => {
  ++sequence;
  window.clearTimeout(timer);
});
</script>

<style scoped lang="scss">
.walletChoices {
  display: grid;
  gap: var(--uiSpace12);
  min-width: 0;

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    .summary {
      display: grid;
      gap: var(--uiSpace4);
      flex: 1 1 200px;
      overflow-wrap: anywhere;
      span { color: var(--uiTextSecondary); }
    }
    .segmentedRadio { max-width: 100%; overflow: auto; }
  }
}
</style>
