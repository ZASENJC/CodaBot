<template>
  <section class="walletRules">
    <div class="row">
      <strong>{{ label }}条件</strong>
      <slot />
      <actionButton variant="secondary" :disabled="!canAddGroup" @click="addGroup">添加{{ label }}组</actionButton>
    </div>
    <div v-for="(group, index) in groups" :key="index" class="group">
      <div class="row">
        <span>第 {{ index + 1 }} 组</span>
        <segmentedRadio v-model="group.mode" :options="modes" :aria-label="label + '组内的匹配方式'" />
        <actionButton :disabled="!canAddCondition" @click="group.conditions.push(emptyCondition())">添加条件</actionButton>
        <actionButton @click="groups.splice(index, 1)">移除组</actionButton>
      </div>
      <div v-for="(condition, position) in group.conditions" :key="position" class="condition">
        <label>条件字段
          <selectBox :modelValue="condition.field" ariaLabel="条件字段"
            @change="group.conditions[position] = emptyCondition(String($event))">
            <selectOption v-for="(name, field) in fields" :key="field" :value="field" :label="name" />
          </selectBox>
        </label>
        <template v-if="condition.field === 'at'">
          <label v-for="bound in bounds" :key="bound">
            {{ bound === "min" ? "起始时间（含）" : "截止时间（不含）" }}
            <input type="datetime-local" step="0.001" :value="localDateTime(condition[bound])"
              @input="setTime(condition, bound, $event)" />
          </label>
        </template>
        <template v-else-if="condition.field === 'cents'">
          <label v-for="bound in bounds" :key="bound">
            {{ bound === "min" ? "最低金额（元）" : "最高金额（元）" }}
            <numberInput :modelValue="inYuan(condition[bound])" :min="0.01" :max="9999999999.99"
              :precision="2" allowEmpty @update:modelValue="condition[bound] = inCents($event)" />
          </label>
        </template>
        <template v-else>
          <label>匹配方式
            <selectBox v-model="condition.op" ariaLabel="匹配方式">
              <selectOption value="eq" label="等于" />
              <selectOption value="contains" label="包含" />
            </selectBox>
          </label>
          <label>条件值
            <selectBox v-if="condition.op === 'eq' && ['kind', 'direction'].includes(condition.field)"
              v-model="condition.value" :ariaLabel="fields[condition.field]">
              <selectOption v-for="kind in billKinds" :key="kind" :value="kind" :label="kinds[kind]" />
            </selectBox>
            <selectBox v-else-if="condition.op === 'eq' && condition.field === 'categoryId'"
              v-model="condition.value" filterable ariaLabel="指定分类">
              <selectOption v-for="option in categoryOptions" :key="option.id" :value="option.id" :label="option.label" />
            </selectBox>
            <textInput v-else v-model="condition.value" maxlength="160" :aria-label="fields[condition.field] + '条件值'" required />
          </label>
        </template>
        <actionButton v-if="group.conditions.length > 1" @click="group.conditions.splice(position, 1)">移除条件</actionButton>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { LifeCategory, LifeWalletCondition, LifeWalletGroup } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import numberInput from "@coda/ui/numberInput";
import segmentedRadio from "@coda/ui/segmentedRadio";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import textInput from "@coda/ui/textInput";
import { categoryLabel, kinds, localDateTime } from "./records";

const props = defineProps<{
  categories: LifeCategory[];
  label: string;
  canAddGroup: boolean;
  canAddCondition: boolean;
}>();
const groups = defineModel<LifeWalletGroup[]>({ required: true });
const modes = [{ label: "全部满足", value: "all" }, { label: "任一满足", value: "any" }];
const fields: Record<string, string> = {
  kind: "账单类型", direction: "资金方向", account: "账户", category: "一级分类名称", subcategory: "二级分类名称",
  categoryId: "指定分类", merchant: "商户", counterparty: "交易对方", purpose: "用途", tag: "标签",
  channel: "渠道", cents: "金额区间", at: "交易时间",
};
const categoryOptions = computed(() => props.categories.map(row => ({
  id: row.id, label: kinds[row.kind] + " · " + categoryLabel(props.categories, row.id) + (row.hidden ? "（已隐藏）" : ""),
})));
const billKinds = ["expense", "income", "refund", "transfer"];
const bounds: ("min" | "max")[] = ["min", "max"];

function emptyCondition(field = "tag"): LifeWalletCondition {
  return { field, op: field === "at" || field === "cents" ? "range" : "eq" };
}
function addGroup() {
  groups.value.push({ mode: "all", conditions: [emptyCondition()] });
}
function setTime(condition: LifeWalletCondition, bound: "min" | "max", event: Event) {
  const input = event.target;
  if (!(input instanceof HTMLInputElement)) return;
  condition[bound] = input.value ? new Date(input.value).getTime() : undefined;
}
function inYuan(cents?: number) {
  return cents == null ? undefined : cents / 100;
}
function inCents(yuan?: number) {
  return yuan == null ? undefined : Math.round(yuan * 100);
}
</script>

<style scoped lang="scss">
.walletRules {
  display: grid;
  gap: var(--uiSpace12);
  min-width: 0;
  .row, .condition {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    .segmentedRadio { max-width: 100%; overflow: auto; }
  }
  .group {
    display: grid;
    gap: var(--uiSpace12);
    min-width: 0;
    background: var(--uiFillSubtle);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusCard);
    .condition {
      align-items: end;
      label {
        min-width: 0;
        flex: 1 1 148px;
        display: grid;
        gap: var(--uiSpace4);
        color: var(--uiTextSecondary);
        input {
          min-width: 0;
          border: 0;
          font: inherit;
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          border-radius: var(--uiRadiusControl);
          padding: var(--uiSpace8);
          &:focus-visible { background: var(--uiInputFocusBg); }
        }
      }
    }
  }
}
</style>
