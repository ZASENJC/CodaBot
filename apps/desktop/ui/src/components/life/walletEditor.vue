<template>
  <form class="walletEditor" :inert="busy" @submit.prevent="preview()">
    <div class="row">
      <label class="name">子钱包名称<textInput v-model="draft.name" maxlength="80" autofocus required /></label>
      <label class="row"><toggleSwitch v-model="draft.enabled" />自动关联</label>
      <actionButton v-if="wallet.id" variant="danger" @click="remove">删除子钱包</actionButton>
    </div>
    <div class="row">
      <label>自动关联范围
        <selectBox v-model="draft.scope" ariaLabel="自动关联范围">
          <selectOption value="all" label="全部历史" />
          <selectOption value="date" label="指定日期起" />
          <selectOption value="now" :label="wallet.scope === 'now' ? '沿用当前起始时刻' : '仅从现在开始'" />
        </selectBox>
      </label>
      <label v-if="draft.scope === 'date'">起始日期（含当日）
        <input v-model="date" type="date" min="1970-01-01" max="2099-12-31" required />
      </label>
      <span v-if="draft.scope === 'date'">{{ result?.wallets?.[0]?.timeZone || zone }}</span>
      <span v-if="draft.scope === 'now'">{{ wallet.scope === "now" && wallet.start != null
        ? momentLabel(wallet.start) + " 起（本机时间）" : "以确认保存的时刻为准" }}</span>
    </div>
    <walletRules v-model="draft.include" label="包含" :categories="categories"
      :canAddGroup="canAddGroup" :canAddCondition="canAddCondition">
      <segmentedRadio v-if="draft.include.length > 1" v-model="draft.mode" :options="modes" aria-label="包含组间的匹配方式" />
    </walletRules>
    <walletRules v-model="draft.exclude" label="排除" :categories="categories"
      :canAddGroup="canAddGroup" :canAddCondition="canAddCondition">
      <span v-if="draft.exclude.length">任一排除组命中即排除</span>
    </walletRules>
    <span v-if="!draft.enabled || !draft.include.length">当前只保留手动加入的账单。</span>
    <span v-else>手动加入或排除优先，规则只匹配已确认的主账。</span>
    <div class="row">
      <actionButton size="medium" @click="cancel">取消</actionButton>
      <actionButton size="medium" nativeType="submit" variant="secondary" :loading="loading"
        :disabled="!draft.name.trim()">预览历史账单</actionButton>
    </div>
    <section v-if="result && result.walletSummary" ref="previewArea" class="preview" aria-live="polite" tabindex="-1">
      <div class="row">
        <strong>{{ removed ? "将移出的账单" : "保存后匹配的账单" }} · {{ result.total }} 笔</strong>
        <span v-if="result.walletSummary.firstAt != null && result.walletSummary.lastAt != null">
          {{ momentLabel(result.walletSummary.firstAt) }} 至 {{ momentLabel(result.walletSummary.lastAt) }}
        </span>
      </div>
      <div class="row">
        <span>收入 {{ money(result.income) }}</span>
        <span>净支出 {{ money(result.expense) }}</span>
        <span>净收支 {{ money(result.walletSummary.net) }}</span>
      </div>
      <div class="row">
        <span>新增 {{ result.walletSummary.added }} 笔 · 移出 {{ result.walletSummary.removed }} 笔</span>
        <actionButton v-if="removed || result.walletSummary.removed" @click="preview(0, !removed)">
          {{ removed ? "查看匹配账单" : "查看移出账单" }}
        </actionButton>
        <actionButton v-if="result.total" :aria-expanded="details" @click="details = !details">
          {{ details ? "收起明细" : "展开明细" }}
        </actionButton>
      </div>
      <template v-if="details">
        <div v-for="item in result.items" :key="item.id" class="row">
          <span>{{ momentLabel(item.at) }} · {{ billLabel(item, categories, result.items) }} · {{ item.title }}</span>
          <strong>{{ money(item.cents ?? 0) }}</strong>
        </div>
        <div v-if="result.total > limit" class="row">
          <actionButton :disabled="!offset" @click="preview(offset - limit, removed)">上一页</actionButton>
          <span>{{ offset / limit + 1 }} / {{ Math.ceil(result.total / limit) }}</span>
          <actionButton :disabled="offset + limit >= result.total" @click="preview(offset + limit, removed)">下一页</actionButton>
        </div>
      </template>
      <div v-if="!removed" class="row">
        <actionButton size="medium" variant="ink" :loading="busy" :disabled="!result.walletToken" @click="save">
          {{ wallet.id ? "确认保存规则" : "确认创建子钱包" }}
        </actionButton>
      </div>
    </section>
  </form>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, toRaw, watch } from "vue";
import type { LifeCategory, LifeResult, LifeWallet } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import segmentedRadio from "@coda/ui/segmentedRadio";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import textInput from "@coda/ui/textInput";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { toast } from "@/components/ui/toast";
import { billLabel, confirmLife, createLifeWriter, lifeError, lifeRequest, localDateTime, momentLabel, money } from "./records";
import walletRules from "./walletRules.vue";

const props = defineProps<{ wallet: LifeWallet; categories: LifeCategory[] }>();
const emit = defineEmits<{ cancel: []; saved: [id?: string]; deleted: [] }>();
const busy = defineModel<boolean>("busy", { required: true });
const initial = structuredClone(toRaw(props.wallet));
const draft = ref({ ...initial, exclude: initial.exclude ?? [] });
const modes = [{ label: "满足全部组", value: "all" }, { label: "满足任一组", value: "any" }];
const groups = computed(() => [...draft.value.include, ...draft.value.exclude]);
const canAddCondition = computed(() => groups.value.reduce((total, group) => total + group.conditions.length, 0) < 64);
const canAddGroup = computed(() => groups.value.length < 32 && canAddCondition.value);
const localZone = Intl.DateTimeFormat().resolvedOptions().timeZone;
function savedDate(wallet: LifeWallet) {
  if (wallet.scope !== "date" || wallet.start == null) return "";
  try {
    return new Intl.DateTimeFormat("sv-SE", { timeZone: wallet.timeZone }).format(wallet.start);
  } catch {
    return localDateTime(wallet.start).slice(0, 10);
  }
}
const originalDate = savedDate(props.wallet);
const date = ref(originalDate);
const sameBoundary = computed(() => props.wallet.scope === draft.value.scope
  && (draft.value.scope !== "date" || originalDate === date.value));
const zone = computed(() => sameBoundary.value ? props.wallet.timeZone ?? localZone : localZone);
const definition = computed<LifeWallet>(() => {
  const wallet = draft.value;
  const start = sameBoundary.value ? props.wallet.start
    : wallet.scope === "date" && date.value ? new Date(date.value + "T00:00:00").getTime() : undefined;
  return { ...wallet, name: wallet.name.trim(), start, timeZone: wallet.scope === "all" ? undefined : zone.value };
});
const initialKey = JSON.stringify(definition.value);
const dirty = computed(() => initialKey !== JSON.stringify(definition.value));
defineExpose({ dirty });
const result = ref<LifeResult>();
const previewArea = ref<HTMLElement>();
const removed = ref(false);
const details = ref(false);
const loading = ref(false);
const offset = ref(0);
const limit = 10;
const write = createLifeWriter();
let sequence = 0;
let requested = false;

// 任何字段变化都撤掉旧授权。预览过的规则切换时间范围时即时重算。
watch(definition, () => {
  ++sequence;
  result.value = undefined;
  loading.value = false;
}, { deep: true, flush: "sync" });
watch([() => draft.value.scope, date], () => {
  if (requested && draft.value.name.trim() && (draft.value.scope !== "date" || date.value)) void preview(0, false, false);
});
onBeforeUnmount(() => { ++sequence; });

async function preview(start = 0, removals = false, focus = true) {
  if (busy.value || loading.value) return;
  const current = ++sequence;
  const previous = result.value?.walletToken;
  requested = true;
  loading.value = true;
  result.value = undefined;
  try {
    const data = await lifeRequest({
      action: "walletPreview", wallet: definition.value, offset: start, limit, walletRemoved: removals,
    });
    if (current !== sequence) return;
    if (!data.walletToken || !data.walletSummary) throw new Error("钱包预览不完整，请重新预览");
    if (previous && previous !== data.walletToken && (start || removals)) {
      throw new Error("匹配结果已变化，请从第一页重新预览");
    }
    result.value = data;
    offset.value = start;
    removed.value = removals;
    if (removals) details.value = true;
    if (focus) {
      await nextTick();
      previewArea.value?.focus();
    }
  } catch (error) { if (current === sequence) lifeError(error); }
  finally { if (current === sequence) loading.value = false; }
}

async function save() {
  const walletToken = result.value?.walletToken;
  if (busy.value || !walletToken || removed.value) return;
  busy.value = true;
  try {
    const response = await write({ action: "walletSave", wallet: definition.value, walletToken });
    toast.success("子钱包已保存");
    emit("saved", response.wallets?.[0]?.id ?? props.wallet.id);
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}
async function remove() {
  const wallet = props.wallet;
  if (busy.value || !wallet.id) return;
  if (!await confirmLife("删除「" + wallet.name + "」的规则和全部关联？主账、原件和其他子钱包会保留。", "删除子钱包")) return;
  busy.value = true;
  try {
    await write({ action: "walletDelete", wallet });
    toast.success("子钱包已删除");
    emit("deleted");
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}
async function cancel() {
  if (!dirty.value || await confirmLife("放弃未保存的钱包规则？", "放弃")) emit("cancel");
}
</script>

<style scoped lang="scss">
.walletEditor {
  display: grid;
  gap: var(--uiSpace16);
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;

  .row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    .name { flex: 1 1 220px; }
    label:not(.row) {
      display: grid;
      min-width: 0;
      gap: var(--uiSpace6);
      color: var(--uiTextSecondary);
      input {
        font: inherit;
        min-width: 0;
        padding: var(--uiSpace8);
        color: var(--uiTextPrimary);
        background: var(--uiFillDefault);
        border: 0;
        border-radius: var(--uiRadiusControl);
        &:focus-visible { background: var(--uiInputFocusBg); }
      }
    }
  }
  .preview {
    display: grid;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusCard);
    background: var(--uiFillSubtle);
    &:focus-visible { background: var(--uiFocusPlate); }
    > .row:last-child { justify-content: end; }
  }
}
</style>
