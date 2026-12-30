<template>
  <form class="entryEditor" @submit.prevent="submit">
    <span v-if="item.conflict" class="wide">冲突副本，保存后将作为独立记录参与统计和提醒。</span>
    <label>类型
      <selectBox v-model="draft.kind" :disabled="!!draft.id" @change="changeKind">
        <selectOption v-for="(label, key) in kinds" :key="key" :value="key" :label="label" />
      </selectBox>
    </label>
    <label>时间<input v-model="at" type="datetime-local" required /></label>
    <label class="wide">标题<textInput v-model="draft.title" maxlength="300" /></label>
    <template v-if="ledger">
      <label>金额（元）<textInput v-model="amount" inputmode="decimal" /></label>
      <label>分类<textInput v-model="category" /></label>
      <label>{{ draft.kind === 'transfer' ? '转出账户' : '账户' }}<textInput v-model="account" /></label>
      <label v-if="draft.kind === 'transfer'">转入账户<textInput v-model="destination" /></label>
    </template>
    <label v-if="draft.kind === 'event'">结束时间<input v-model="until" type="datetime-local" required /></label>
    <label v-if="agenda">提前提醒（分钟）<numberInput v-model="alert" :min="0" :max="525600" /></label>
    <template v-if="draft.kind === 'later'">
      <label>电脑提醒位置
        <selectBox v-model="target">
          <selectOption value="desktop" label="打开 Coda" />
          <selectOption value="harness" label="进入 Harness" />
          <selectOption value="work" label="进入 Work" />
        </selectBox>
      </label>
      <label>网页链接<textInput v-model="link" /></label>
    </template>
    <label v-else-if="draft.kind !== 'note'">重复
      <selectBox v-model="cycle">
        <selectOption v-for="(label, key) in cycles" :key="key" :value="key" :label="label" />
      </selectBox>
    </label>
    <label>标签（逗号分隔）<textInput v-model="tags" /></label>
    <label class="wide">正文<textInput v-model="body" type="textarea" :rows="5" /></label>
    <label class="pin"><toggleSwitch v-model="pinned" />置顶</label>
    <div class="actions">
      <actionButton variant="secondary" :disabled="busy" @click="emit('cancel')">取消</actionButton>
      <actionButton nativeType="submit" variant="ink" :loading="busy" :disabled="!draft.title.trim()">保存</actionButton>
    </div>
  </form>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import type { LifeEntry } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import numberInput from "@coda/ui/numberInput";
import textInput from "@coda/ui/textInput";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { toast } from "@/components/ui/toast";
import { kinds, cycles } from "./records";

const props = defineProps<{ item: LifeEntry; busy: boolean }>();
const emit = defineEmits<{ save: [entry: LifeEntry]; cancel: [] }>();
const draft = ref({ ...props.item });
const target = ref(props.item.target ?? "desktop");
const link = ref(props.item.link ?? "");
const amount = ref(props.item.cents ? (props.item.cents / 100).toFixed(2) : "");
const category = ref(props.item.category ?? "");
const account = ref(props.item.account ?? "");
const destination = ref(props.item.destination ?? "");
const cycle = ref(props.item.cycle ?? "once");
const tags = ref(props.item.tags?.join("，") ?? "");
const pinned = ref(!!props.item.pinned);
const body = ref(props.item.body ?? "");
const alert = ref(props.item.alert ?? 0);
const ledger = computed(() => ["income", "expense", "transfer", "refund", "budget"].includes(draft.value.kind));
const agenda = computed(() => ["event", "reminder"].includes(draft.value.kind));
function dateField(time: number) {
  return new Date(time - new Date(time).getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}
const at = ref(dateField(props.item.at));
const until = ref(dateField(props.item.until ?? props.item.at + 3600000));
function changeKind() {
  if (draft.value.kind === "event") until.value = dateField(new Date(at.value).getTime() + 3600000);
}
function submit() {
  if (ledger.value && !/^\d{1,10}(\.\d{1,2})?$/.test(amount.value)) {
    toast.error("请输入最多两位小数的金额");
    return;
  }
  const item: LifeEntry = {
    ...draft.value, at: at.value === dateField(props.item.at) ? props.item.at : new Date(at.value).getTime(),
    body: body.value || undefined, tags: tags.value.split(/[,，]/).map(s => s.trim()).filter(Boolean),
    target: draft.value.kind === "later" ? target.value : undefined,
    link: link.value.trim() || undefined,
    pinned: pinned.value, cycle: cycle.value !== "once" && !["note", "later"].includes(draft.value.kind) ? cycle.value : undefined,
    alert: agenda.value ? alert.value : undefined,
    until: draft.value.kind === "event" ? new Date(until.value).getTime() : undefined,
    cents: ledger.value ? Math.round(Number(amount.value) * 100) : undefined,
    account: ledger.value && account.value.trim() || undefined,
    category: ledger.value && category.value.trim() || undefined,
    destination: draft.value.kind === "transfer" && destination.value.trim() || undefined,
  };
  emit("save", item);
}
</script>

<style scoped lang="scss">
.entryEditor {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 270px), 1fr));
  gap: var(--uiSpace16);

  label {
    display: grid;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);

    input {
      padding: var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusControl);
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
      font: inherit;
    }
  }

  .wide { grid-column: 1 / -1; }
  .actions, .pin { display: flex; align-items: center; gap: var(--uiSpace8); }
  .actions { justify-content: end; }
}
</style>
