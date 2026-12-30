<template>
  <form class="entryEditor" @submit.prevent="submit">
    <span v-if="item.conflict" class="wide">冲突副本，保存后将作为独立记录参与统计和提醒。</span>
    <label>类型
      <selectBox v-model="draft.kind" :disabled="!!draft.id" @change="changeKind">
        <selectGroup v-for="section in sections" :key="section.label" :label="section.label">
          <selectOption v-for="key in section.types" :key="key" :value="key" :label="kinds[key]" />
        </selectGroup>
      </selectBox>
    </label>
    <label>{{ timeLabel }}<input v-model="at" type="datetime-local" required /></label>
    <label class="wide">标题<textInput v-model="draft.title" maxlength="300" /></label>
    <template v-if="ledger">
      <label>金额（元）<textInput v-model="amount" inputmode="decimal" /></label>
      <label>分类<textInput v-model="category" /></label>
      <label>{{ draft.kind === 'transfer' ? '转出账户' : '账户' }}<textInput v-model="account" /></label>
      <label v-if="draft.kind === 'transfer'">转入账户<textInput v-model="destination" /></label>
    </template>
    <label v-if="draft.kind === 'deadline'">到期类型<textInput v-model="category" /></label>
    <label v-if="canLocate || hasExpiry">位置<textInput v-model="address" /></label>
    <label v-if="draft.kind === 'parcel' || draft.kind === 'belonging'">{{ draft.kind === 'parcel' ? "取件码" : "型号" }}<textInput v-model="code" /></label>
    <template v-if="canLocate">
      <div class="pin">
        <actionButton :disabled="locating" @click="locate">记录当前位置</actionButton>
        <a v-if="mapUrl" :href="mapUrl" target="_blank" rel="noopener noreferrer">查看地图</a>
        <actionButton v-if="draft.latitude != null" @click="clearPoint">移除坐标</actionButton>
      </div>
      <span v-if="draft.accuracy != null">定位误差约 {{ draft.accuracy }} 米</span>
      <span v-if="draft.kind === 'parking' && draft.id">已停 {{ elapsed }} 分钟</span>
    </template>
    <label v-if="hasExpiry" class="pin"><toggleSwitch v-model="hasDate" />设置期限</label>
    <label v-if="draft.kind === 'event' || hasExpiry && hasDate">{{ draft.kind === "event" ? "结束时间" : "到期时间" }}<input v-model="until" type="datetime-local" required /></label>
    <label v-if="hasExpiry && hasDate" class="pin"><toggleSwitch v-model="notify" />到期提醒</label>
    <label v-if="agenda || hasExpiry && expires">提前提醒（分钟）<numberInput v-model="alert" :min="0" :max="525600" /></label>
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
    <label v-else-if="agenda || ledger">重复
      <selectBox v-model="cycle">
        <selectOption v-for="(label, key) in cycles" :key="key" :value="key" :label="label" />
      </selectBox>
    </label>
    <label>标签（逗号分隔）<textInput v-model="tags" /></label>
    <label class="wide">正文<textInput v-model="body" type="textarea" :rows="5" /></label>
    <actionButton v-if="draft.kind === 'scan' && body" @click="table">提取表格为 CSV</actionButton>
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
import selectGroup from "@coda/ui/selectGroup";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { toast } from "@/components/ui/toast";
import { kinds, sections, cycles, lifeRequest } from "./records";
import { saveDownload } from "./collect";

const props = defineProps<{ item: LifeEntry; busy: boolean }>();
const emit = defineEmits<{ save: [entry: LifeEntry]; cancel: [] }>();
const draft = ref({ ...props.item });
const target = ref(props.item.target ?? "desktop");
const link = ref(props.item.link ?? "");
const amount = ref(props.item.cents ? (props.item.cents / 100).toFixed(2) : "");
const category = ref(props.item.category ?? "");
const account = ref(props.item.account ?? "");
const destination = ref(props.item.destination ?? "");
const cycle = ref(props.item.cycle ?? (props.item.kind === "subscription" ? "monthly" : "once"));
const tags = ref(props.item.tags?.join("，") ?? "");
const pinned = ref(!!props.item.pinned);
const body = ref(props.item.body ?? "");
const alert = ref(props.item.alert ?? 0);
const ledger = computed(() => ["income", "expense", "transfer", "refund", "budget", "subscription"].includes(draft.value.kind));
const agenda = computed(() => ["event", "reminder", "subscription", "deadline"].includes(draft.value.kind));
const canLocate = computed(() => ["parking", "place"].includes(draft.value.kind));
const hasExpiry = computed(() => ["belonging", "parcel", "parking"].includes(draft.value.kind));
const hasDate = ref(props.item.until != null);
const notify = ref(!props.item.until || props.item.alert != null);
const expires = computed(() => hasDate.value && notify.value);
const address = ref(props.item.address ?? "");
const code = ref(props.item.code ?? "");
const locating = ref(false);
const elapsed = computed(() => Math.max(0, Math.floor((Date.now() - draft.value.at) / 60000)));
const timeLabel = computed(() => draft.value.kind === "subscription" ? "下次续费" : draft.value.kind === "deadline" ? "到期时间" : "时间");
const mapUrl = computed(() => {
  const { latitude, longitude } = draft.value;
  const point = latitude != null && longitude != null ? latitude / 1e6 + "," + longitude / 1e6 : address.value;
  return point ? "https://maps.apple.com/?q=" + encodeURIComponent(point) : undefined;
});
function clearPoint() {
  draft.value.latitude = draft.value.longitude = draft.value.accuracy = undefined;
}
function locate() {
  if (!navigator.geolocation) { toast.info("设备未提供定位，请填写位置"); return; }
  locating.value = true;
  navigator.geolocation.getCurrentPosition(({ coords }) => {
    draft.value.latitude = Math.round(coords.latitude * 1e6);
    draft.value.longitude = Math.round(coords.longitude * 1e6);
    draft.value.accuracy = Math.round(coords.accuracy);
    locating.value = false;
  }, () => {
    locating.value = false;
    toast.warning("无法定位，请填写位置");
  }, { enableHighAccuracy: true, timeout: 12000 });
}
async function table() {
  try {
    const result = await lifeRequest({ action: "table", text: body.value });
    if (result.file) saveDownload(result.file, "表格.csv");
  } catch (error) { toast.error(error instanceof Error ? error.message : "提取失败"); }
}
function dateField(time: number) {
  return new Date(time - new Date(time).getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}
const at = ref(dateField(props.item.at));
const until = ref(dateField(props.item.until ?? props.item.at + 3600000));
function changeKind() {
  if (draft.value.kind === "subscription" && cycle.value === "once") cycle.value = "monthly";
  if (draft.value.kind === "event") until.value = dateField(new Date(at.value).getTime() + 3600000);
}
function submit() {
  if (!canLocate.value) clearPoint();
  if (ledger.value && !/^\d{1,10}(\.\d{1,2})?$/.test(amount.value)) {
    toast.error("请输入最多两位小数的金额");
    return;
  }
  const item: LifeEntry = {
    ...draft.value, at: at.value === dateField(props.item.at) ? props.item.at : new Date(at.value).getTime(),
    body: body.value || undefined, tags: tags.value.split(/[,，]/).map(s => s.trim()).filter(Boolean),
    target: draft.value.kind === "later" ? target.value : undefined,
    link: link.value.trim() || undefined,
    address: (hasExpiry.value || canLocate.value) && address.value.trim() || undefined,
    code: ["parcel", "belonging"].includes(draft.value.kind) && code.value.trim() || undefined,
    pinned: pinned.value, cycle: cycle.value !== "once" && (agenda.value || ledger.value) ? cycle.value : undefined,
    alert: agenda.value || hasExpiry.value && expires.value ? alert.value : undefined,
    until: draft.value.kind === "event" || hasExpiry.value && hasDate.value ? new Date(until.value).getTime() : undefined,
    cents: ledger.value ? Math.round(Number(amount.value) * 100) : undefined,
    account: ledger.value && account.value.trim() || undefined,
    category: (ledger.value || draft.value.kind === "deadline") && category.value.trim() || undefined,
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
