<template>
  <form v-if="item.transferPeer || pairing" class="entryEditor" :inert="busy || confirming"
    @submit.prevent="item.transferPeer ? saveChoices() : mergeTransfer()">
    <span v-if="item.conflict" class="wide">冲突副本</span>
    <template v-if="item.transferPeer">
      <div class="wide transferDetail">本人转出 · {{ item.account }}<br />{{ transferLabel(item) }}</div>
      <div class="wide transferDetail">本人转入 · {{ item.transferPeer.account }}<br />{{ transferLabel(item.transferPeer) }}</div>
      <div v-if="item.body" class="wide transferDetail">转出原文<br />{{ item.body }}</div>
      <div v-if="item.transferPeer.body" class="wide transferDetail">转入原文<br />{{ item.transferPeer.body }}</div>
      <walletChoices v-if="confirmedRoot" v-model="choices" class="wide" :entry="item" />
      <div class="wide actions">
        <actionButton @click="emit('cancel')">返回</actionButton>
        <actionButton v-if="confirmedRoot" nativeType="submit" size="medium" variant="ink"
          :loading="busy" :disabled="!onlyChoices">保存归属</actionButton>
      </div>
    </template>
    <template v-else>
      <div class="wide transferDetail">{{ fromIncome ? "转入" : "转出" }} · {{ transferLabel(item) }}</div>
      <label class="wide">对应的{{ fromIncome ? "转出" : "转入" }}流水
        <selectBox v-model="peerId" filterable ariaLabel="选择对应流水">
          <selectOption v-for="row in candidates" :key="row.id" :value="row.id" :label="transferLabel(row)" />
        </selectBox>
      </label>
      <div v-if="peer" class="wide transferDetail" role="status">{{ transferLabel(peer) }}</div>
      <label>本人{{ fromIncome ? "转入" : "转出" }}账户
        <textInput v-model="account" maxlength="100" :disabled="!!item.account" />
      </label>
      <label v-if="peer">本人{{ fromIncome ? "转出" : "转入" }}账户
        <textInput v-model="peerAccount" maxlength="100" :disabled="!!peer.account" />
      </label>
      <div class="wide actions">
        <actionButton @click="pairing = false">返回编辑</actionButton>
        <actionButton nativeType="submit" variant="ink" :disabled="!peer || !account.trim() || !peerAccount.trim()">
          核对并合并
        </actionButton>
      </div>
    </template>
  </form>
  <form v-else class="entryEditor" :inert="busy || finding" @submit.prevent="submit(false)">
    <span v-if="item.conflict" class="wide">冲突副本，保存后将作为独立记录参与统计和提醒。</span>
    <div v-if="item.pending" class="wide review" role="status">
      <strong>{{ item.receiptIssue || "待确认" }}</strong>
      <span>确认后计入主钱包，也可以稍后处理。</span>
      <actionButton v-if="item.asset && item.id" variant="secondary" @click="downloadAsset(item)">下载原件</actionButton>
    </div>
    <span v-else-if="bill && item.id" class="wide">正在编辑主账，修改会同步反映在所有引用此账单的子钱包。</span>
    <details v-if="screenshot" class="wide screenshot">
      <summary>核对本次截图</summary>
      <span v-if="previewFailed" role="alert">当前设备无法预览此格式，请对照原图核对。</span>
      <img v-else :src="screenshot" alt="本次支付截图" @error="previewFailed = true" />
    </details>
    <span v-if="bill && (receipt || item.pending) && item.transactionId" class="wide transaction">交易标识 · {{ item.transactionId }}</span>
    <label>{{ item.pending ? "收支性质" : "类型" }}
      <selectBox v-model="draft.kind" :disabled="!!draft.id && !item.pending" @change="changeKind">
        <selectGroup v-for="section in availableSections" :key="section.label" :label="section.label">
          <selectOption v-for="key in section.types" :key="key" :value="key" :label="kinds[key]" />
        </selectGroup>
      </selectBox>
    </label>
    <label>{{ timeLabel }}<input v-model="at" type="datetime-local" required /></label>
    <label class="wide">标题<textInput v-model="draft.title" maxlength="300" /></label>
    <template v-if="ledger">
      <label>金额（元）<textInput v-model="amount" inputmode="decimal" /></label>
      <label v-if="!bill">分类<textInput v-model="category" /></label>
      <label v-if="draft.kind === 'transfer'">资金方向
        <selectBox v-model="transferDirection" ariaLabel="资金方向" @change="changeDirection">
          <selectOption value="" label="待核对" />
          <selectOption value="income" label="转入" />
          <selectOption value="expense" label="转出" />
          <selectOption v-if="!needsPeer" value="internal" label="本人互转" />
        </selectBox>
      </label>
      <label>{{ internal ? '转出账户' : '账户' }}<textInput v-model="account" /></label>
      <label v-if="internal">转入账户<textInput v-model="destination" /></label>
    </template>
    <template v-if="bill">
      <checkBox v-if="item.pending && !personalTransfer && !item.counterparty && ['income', 'expense'].includes(draft.kind)"
        v-model="asTransfer" class="wide">
        按转账核对用途
      </checkBox>
      <label v-if="external || (receipt && item.counterparty && !internal)">交易对方<textInput v-model="counterparty" maxlength="100" /></label>
      <label v-if="!internal && (!external || (receipt && item.merchant))">商户<textInput v-model="merchant" maxlength="100" /></label>
      <label>渠道<textInput v-model="channel" maxlength="100" :disabled="channelLocked" /></label>
      <label v-if="pendingBill && item.kind !== 'refund'">交易流水号
        <textInput v-model="transactionId" maxlength="200" :disabled="!!item.transactionId" />
      </label>
      <label v-if="!internal">商品或用途<textInput v-model="purpose" maxlength="100" /></label>
      <actionButton v-if="canPair && (!external || !direction)" :loading="finding" @click="findPeer">本人互转</actionButton>
      <div v-if="external && direction" class="wide purposes" role="group" aria-label="本笔转账用途">
        <actionButton v-for="option in purposes" :key="option.label" size="small"
          :variant="purpose === option.label ? 'ink' : 'secondary'" @click="selectPurpose(option.label, option.id)">
          {{ option.label }}
        </actionButton>
      </div>
      <refundSource v-if="draft.kind === 'refund'" class="wide" :sourceId="refundOf"
        :repeating="cycle !== 'once'" :categories="categories" @select="selectSource" />
      <categoryPicker v-if="direction && !internal && !refundOf" v-model="selection" class="wide" bill
        :categories="categories" :direction="direction" :original="original" />
      <checkBox v-if="canRemember" v-model="remember" class="wide">
        记住此{{ external ? "对方" : "商户" }}、方向和用途的分类规则
      </checkBox>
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
        <selectOption v-for="(label, key) in cycles" :key="key" :value="key" :label="label"
          :disabled="!!refundOf && key !== 'once'" />
      </selectBox>
    </label>
    <label>标签（逗号分隔）<textInput v-model="tags" /></label>
    <label class="wide">正文<textInput v-model="body" type="textarea" :rows="5" /></label>
    <actionButton v-if="draft.kind === 'scan' && body" @click="table">提取表格为 CSV</actionButton>
    <label class="pin"><toggleSwitch v-model="pinned" />置顶</label>
    <walletChoices v-if="bill && !batch && !item.conflict" v-model="choices" class="wide"
      :entry="matchOriginal ? item : entry" />
    <span v-if="bill && batch" class="wide">批量录入按规则关联，保存后可逐笔调整子钱包。</span>
    <div class="wide actions">
      <actionButton v-if="item.pending && item.id" variant="danger" :disabled="busy" @click="emit('remove', item)">
        <icon-trash :size="16" />丢弃本笔
      </actionButton>
      <actionButton variant="secondary" :disabled="busy" @click="emit('cancel')">取消</actionButton>
      <actionButton v-if="bill && (item.pending || !item.id)" size="medium" :disabled="busy || !draft.title.trim()"
        @click="submit(true)">稍后处理</actionButton>
      <actionButton nativeType="submit" size="medium" variant="ink" :loading="busy" :disabled="!draft.title.trim()">
        {{ onlyChoices ? "保存归属" : bill ? "确认本笔" : "保存" }}
      </actionButton>
    </div>
  </form>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconTrash } from "@tabler/icons-vue";
import type { LifeCategory, LifeEntry, LifeTransferPeer, LifeWalletChoice } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import checkBox from "@coda/ui/checkBox";
import numberInput from "@coda/ui/numberInput";
import textInput from "@coda/ui/textInput";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import selectGroup from "@coda/ui/selectGroup";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { toast } from "@/components/ui/toast";
import { confirmLife, kinds, sections, cycles, isBill, lifeError, lifeRequest, money } from "./records";
import categoryPicker from "./categoryPicker.vue";
import refundSource from "./refundSource.vue";
import walletChoices from "./walletChoices.vue";
import { downloadAsset, saveDownload } from "./collect";

const props = defineProps<{
  item: LifeEntry; busy: boolean; categories: LifeCategory[]; batch?: boolean;
  initialChoices?: LifeWalletChoice[]; initialRemember?: boolean; screenshot?: string;
}>();
const emit = defineEmits<{
  save: [entry: LifeEntry, remember: boolean, choices: LifeWalletChoice[]];
  choose: [item: LifeEntry, choices: LifeWalletChoice[]];
  remove: [item: LifeEntry];
  defer: [];
  cancel: [];
}>();
const draft = ref({ ...props.item });
const previewFailed = ref(false);
const choices = ref(props.initialChoices?.slice() ?? []);
const refundOf = ref(props.item.refundOf);
const source = ref<LifeEntry>();
async function selectSource(row?: LifeEntry) {
  if (row && (choices.value.length || props.item.id && !props.item.refundOf)
    && !await confirmLife("关联后退款跟随原支出，将清除该笔退款的独立钱包归属。", "确认关联")) return;
  source.value = row;
  refundOf.value = row?.id;
  if (row) choices.value = [];
}
const availableSections = props.item.id && props.item.pending
  ? [{ label: "账本", types: sections[0].types.filter(isBill) }] : sections;
const target = ref(props.item.target ?? "desktop");
const link = ref(props.item.link ?? "");
const amount = ref(props.item.cents ? (props.item.cents / 100).toFixed(2) : "");
const category = ref(props.item.category ?? "");
const account = ref(props.item.account ?? "");
const destination = ref(props.item.destination ?? "");
const bill = computed(() => isBill(draft.value.kind));
const merchant = ref(props.item.merchant ?? "");
const counterparty = ref(props.item.counterparty ?? "");
const purpose = ref(props.item.purpose ?? "");
const channel = ref(props.item.channel ?? "");
const transactionId = ref(props.item.transactionId ?? "");
const pendingBill = !!props.item.id && !!props.item.pending && isBill(props.item.kind);
const receipt = !!(props.item.imageDigest || props.item.receiptIssue || props.item.receiptPage || props.item.tags?.includes("票据"));
const personalTransfer = receipt && (props.item.kind === "transfer" || !!props.item.counterparty || props.item.tags?.includes("个人转账"));
const initialDirection = props.item.direction === "in" ? "income" : props.item.direction === "out" ? "expense" : props.item.direction;
const channelLocked = !!props.item.transactionId && (!pendingBill || !!props.item.channel);
const manualTransfer = props.item.kind === "transfer" && (!!props.item.destination
  || !props.item.direction && ["本人互转", "内部划转"].includes(purpose.value));
const needsPeer = pendingBill && !manualTransfer;
const canPair = needsPeer && !props.batch && !props.item.conflict && props.item.kind !== "refund";
const transferDirection = ref(manualTransfer ? "internal" : initialDirection ?? "");
const internal = computed(() => draft.value.kind === "transfer" && transferDirection.value === "internal");
const asTransfer = ref(receipt ? !!personalTransfer : !!props.item.counterparty || !!props.item.pending && !!initialDirection);
const external = computed(() => !internal.value && (draft.value.kind === "transfer"
  || ["income", "expense"].includes(draft.value.kind) && asTransfer.value));
const direction = computed(() => {
  if (draft.value.kind === "transfer") return internal.value ? "" : transferDirection.value;
  return draft.value.kind === "refund" ? "expense" : draft.value.kind;
});
function billDirection() {
  if (!bill.value) return;
  if (internal.value) return receipt ? undefined : initialDirection;
  // 退款资金转入，分类跟随原支出。
  if (draft.value.kind === "refund") return receipt ? "income" : initialDirection;
  if (external.value || initialDirection) return direction.value || undefined;
}
const original = computed(() => {
  if (props.item.kind !== draft.value.kind) return "";
  if (draft.value.kind === "transfer" && initialDirection && direction.value !== initialDirection) return "";
  if (["待确认", "待分类"].includes(props.item.category ?? "")) return "";
  return [props.item.category, props.item.subcategory].filter(Boolean).join(" / ") || props.item.categoryId;
});
const selection = ref(props.item.categoryId ?? (original.value ? "original" : props.item.category === "待分类" ? "unclassified" : ""));
const selected = computed(() => props.categories.find(row => row.id === selection.value));
const remember = ref(!!props.initialRemember);
const canRemember = computed(() => !props.batch && !internal.value && draft.value.kind !== "refund"
  && selected.value && !selected.value.hidden && !!purpose.value.trim() && purpose.value.trim() !== "其他用途"
  && !!(external.value ? counterparty.value : merchant.value).trim());
watch([selection, purpose, merchant, counterparty, direction, external], () => { remember.value = false; });
const purposes = computed(() => [
  ...(direction.value === "income"
    ? [{ label: "经营回款", id: "income.business" }, { label: "收到工资", id: "income.salary" }]
    : [{ label: "发放工资", id: "expense.work" }, { label: "兼职结算", id: "expense.work" }]),
  ...(!needsPeer || canPair ? [{ label: "本人互转", id: "" }] : []),
  { label: "其他用途", id: direction.value + ".other" },
]);

function selectPurpose(label: string, id: string) {
  if (label === "本人互转") {
    if (needsPeer) return findPeer();
    draft.value.kind = "transfer";
    transferDirection.value = "internal";
  }
  purpose.value = label;
  selection.value = id;
}
watch(internal, value => {
  if (!receipt || !props.item.pending || initialDirection !== "income") return;
  if (value && !destination.value) {
    destination.value = account.value;
    account.value = "";
  } else if (!value && !account.value) {
    account.value = destination.value;
    destination.value = "";
  }
});
function changeDirection() {
  selection.value = "";
  if (internal.value) purpose.value = "本人互转";
  else if (["本人互转", "内部划转"].includes(purpose.value)) purpose.value = "";
}
function billCategory() {
  if (!bill.value) return (ledger.value || draft.value.kind === "deadline") && category.value.trim() || undefined;
  if (selection.value === "original" || selection.value === props.item.categoryId) return props.item.category;
  if (selection.value === "unclassified") return "待分类";
  const row = selected.value;
  return row?.parentId ? props.categories.find(parent => parent.id === row.parentId)?.name : row?.name;
}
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
  changeDirection();
  if (draft.value.kind !== "refund") {
    refundOf.value = undefined;
    source.value = undefined;
  }
  category.value = "";
  if (draft.value.kind === "subscription" && cycle.value === "once") cycle.value = "monthly";
  if (draft.value.kind === "event") until.value = dateField(new Date(at.value).getTime() + 3600000);
}
const entry = computed<LifeEntry>(() => {
  const preserve = selection.value === "original" || selection.value === props.item.categoryId;
  return {
    ...draft.value, at: at.value === dateField(props.item.at) ? props.item.at : new Date(at.value).getTime(),
    body: body.value || undefined, tags: tags.value.split(/[,，]/).map(s => s.trim()).filter(Boolean),
    target: draft.value.kind === "later" ? target.value : undefined,
    link: link.value.trim() || undefined,
    address: (hasExpiry.value || canLocate.value) && address.value.trim() || undefined,
    code: ["parcel", "belonging"].includes(draft.value.kind) && code.value.trim() || undefined,
    pinned: pinned.value, cycle: cycle.value !== "once" && (agenda.value || ledger.value) ? cycle.value : undefined,
    alert: agenda.value || hasExpiry.value && expires.value ? alert.value : undefined,
    until: draft.value.kind === "event" || hasExpiry.value && hasDate.value ? new Date(until.value).getTime() : undefined,
    cents: ledger.value && amount.value ? Math.round(Number(amount.value) * 100) : undefined,
    account: ledger.value && account.value.trim() || undefined,
    category: billCategory(),
    categoryId: bill.value ? (preserve ? props.item.categoryId : selected.value?.id) : undefined,
    subcategory: bill.value ? (preserve ? props.item.subcategory : selected.value?.parentId ? selected.value.name : undefined) : undefined,
    refundOf: refundOf.value,
    ...(source.value && {
      category: source.value.category, categoryId: source.value.categoryId, subcategory: source.value.subcategory,
    }),
    direction: billDirection(),
    merchant: bill.value && merchant.value.trim() || undefined,
    counterparty: bill.value && (receipt || external.value || internal.value || draft.value.kind === "refund")
      && counterparty.value.trim() || undefined,
    purpose: internal.value ? purpose.value.trim() || "本人互转" : bill.value && purpose.value.trim() || undefined,
    transactionId: bill.value ? props.item.transactionId ?? (transactionId.value.trim() || undefined) : undefined,
    channel: bill.value && (channelLocked ? props.item.channel : channel.value.trim()) || undefined,
    pending: undefined,
    receiptIssue: undefined,
    destination: internal.value && destination.value.trim() || undefined,
  };
});

type TransferRow = LifeEntry & Pick<LifeTransferPeer, "id" | "revision" | "channel" | "transactionId" | "cents">;
function hasIdentity(row: LifeEntry): row is TransferRow {
  return !!row.id && !!row.revision && !!row.channel && !!row.transactionId && !!row.cents;
}
function transferLabel(row: LifeEntry | LifeTransferPeer) {
  return [new Date(row.at).toLocaleString(), money(row.cents ?? 0), row.channel, row.transactionId,
    row.title, row.source].filter(Boolean).join(" · ");
}
const fromIncome = (initialDirection ?? props.item.kind) === "income";
const pairing = ref(false);
const finding = ref(false);
const confirming = ref(false);
const candidates = ref<TransferRow[]>([]);
const peerId = ref("");
const peer = computed(() => candidates.value.find(row => row.id === peerId.value));
const peerAccount = ref("");
watch(peer, row => { peerAccount.value = row?.account ?? ""; });

async function findPeer() {
  const row = props.item;
  if (!canPair || finding.value || props.busy) return;
  if (!hasIdentity(row)) {
    toast.error("请先补齐渠道和流水号，点「稍后处理」保存后再关联");
    return;
  }
  const edited = entry.value;
  if (edited.kind !== row.kind || (edited.direction ?? edited.kind) !== (initialDirection ?? row.kind)
    || edited.at !== row.at || edited.cents !== row.cents || edited.cycle !== row.cycle
    || edited.title !== row.title || body.value !== (row.body ?? "") || pinned.value !== !!row.pinned
    || tags.value !== (row.tags?.join("，") ?? "") || channel.value !== row.channel
    || (row.account && account.value !== row.account)) {
    toast.error("请先点「稍后处理」保存本笔修改，再关联另一侧流水");
    return;
  }
  finding.value = true;
  try {
    const result = await lifeRequest({ action: "list", transferFor: row.id });
    candidates.value = result.items.filter(hasIdentity);
    if (!candidates.value.length) {
      toast.info("请核对 24 小时内同额、反向的待确认流水及其渠道和流水号");
      return;
    }
    peerId.value = "";
    pairing.value = true;
  } catch (error) { lifeError(error); }
  finally { finding.value = false; }
}

async function mergeTransfer() {
  const row = props.item;
  if (props.busy || confirming.value || !pairing.value || !hasIdentity(row) || !peer.value) return;
  const [outgoing, incoming] = fromIncome ? [peer.value, row] : [row, peer.value];
  const from = (fromIncome ? peerAccount.value : account.value).trim();
  const to = (fromIncome ? account.value : peerAccount.value).trim();
  if (!from || !to || from === to) {
    toast.error("请核实两个不同的本人账户");
    return;
  }
  const transferPeer: LifeTransferPeer = {
    id: incoming.id, revision: incoming.revision, title: incoming.title, at: incoming.at, cents: incoming.cents,
    account: to, channel: incoming.channel, transactionId: incoming.transactionId, source: incoming.source,
  };
  confirming.value = true;
  try {
    const message = "确认两账户均为本人所有，将已保存的两笔流水合并为一次内部划转？\n"
      + from + " → " + to + " · " + money(outgoing.cents) + "，不计入收支。"
      + (choices.value.length ? "\n同时调整 " + choices.value.length + " 个子钱包的归属。" : "");
    if (!await confirmLife(message, "确认合并")) return;
    emit("save", {
      ...outgoing, kind: "transfer", purpose: "本人互转", direction: "expense", pending: undefined,
      category: undefined, categoryId: undefined, subcategory: undefined, receiptIssue: undefined,
      account: from, destination: to, transferPeer,
    }, false, choices.value);
  } finally { confirming.value = false; }
}

// 仅改归属时按原账匹配。待确认和已编辑的转账交给宿主按保存时的草稿分类。
const confirmedRoot = !!props.item.id && !!props.item.revision && isBill(props.item.kind)
  && !props.item.pending && !props.item.conflict && !props.item.refundOf && !props.batch;
const originalEntry = JSON.stringify(entry.value);
const unchanged = computed(() => !remember.value && JSON.stringify(entry.value) === originalEntry);
const matchOriginal = computed(() => confirmedRoot && unchanged.value);
const onlyChoices = computed(() => matchOriginal.value && choices.value.length > 0);
function saveChoices() {
  if (onlyChoices.value && !props.busy) emit("choose", props.item, choices.value);
}
async function submit(later: boolean) {
  if (props.busy || finding.value || !draft.value.title.trim()) return;
  if (pendingBill && !props.item.transactionId && transactionId.value.trim() && !channel.value.trim()) {
    toast.error("补录流水号时请填写对应渠道");
    return;
  }
  if (later && pendingBill && !choices.value.length && unchanged.value) {
    emit("defer");
    return;
  }
  if (onlyChoices.value && !later) return saveChoices();
  if (source.value && (source.value.cycle || cycle.value !== "once")) {
    toast.error("关联时，退款和原支出都须设为「不重复」");
    return;
  }
  if (!Number.isFinite(entry.value.at)) {
    toast.error("请核对记录时间");
    return;
  }
  if (!canLocate.value) clearPoint();
  const unknownAmount = later && props.item.pending && !props.item.cents && !amount.value;
  if (ledger.value && !unknownAmount && (!/^\d{1,10}(\.\d{1,2})?$/.test(amount.value) || !Number(amount.value))) {
    toast.error("请输入大于零、最多两位小数的金额");
    return;
  }
  if (!later && external.value && (!direction.value || !purpose.value.trim())) {
    toast.error("请核对转账方向和本笔用途，或稍后处理");
    return;
  }
  if (!later && internal.value && (!account.value.trim() || !destination.value.trim() || account.value.trim() === destination.value.trim())) {
    toast.error("本人互转需要不同的转出和转入账户");
    return;
  }
  if ((later || !bill.value) && choices.value.length && !await confirmLife("本次无法关联子钱包，放弃手动归属调整？", "继续")) return;
  const links = bill.value && !later && !refundOf.value ? choices.value : [];
  emit("save", {
    ...entry.value,
    pending: props.item.pending ? later : later || undefined,
    receiptIssue: later ? props.item.receiptIssue : undefined,
  }, !later && !!canRemember.value && remember.value, links);
}
</script>

<style scoped lang="scss">
.entryEditor {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 270px), 1fr));
  gap: var(--uiSpace16);

  > label:not(.checkBox, .pin) {
    display: grid;
    min-width: 0;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);

    input {
      min-width: 0;
      padding: var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusControl);
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
      font: inherit;
      &:focus-visible { background: var(--uiInputFocusBg); }
    }
  }

  .wide { grid-column: 1 / -1; }
  .transferDetail { overflow-wrap: anywhere; white-space: pre-wrap; }
  .screenshot {
    summary {
      cursor: pointer;
      &:focus-visible { background: var(--uiFocusPlate); }
    }
    img { display: block; max-width: 100%; max-height: 50dvh; margin-block-start: var(--uiSpace8); }
  }
  .transaction, .review { overflow-wrap: anywhere; }
  .actions, .pin, .purposes, .review { display: flex; flex-wrap: wrap; align-items: center; gap: var(--uiSpace8); }
  .actions { justify-content: end; }
}
</style>
