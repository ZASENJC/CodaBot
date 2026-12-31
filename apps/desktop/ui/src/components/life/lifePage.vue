<template>
  <modalDialog :modelValue="true" class="workDialog" width="840px" :title="title" :beforeClose="discard" @close="emit('close')">
    <div class="lifePage">
      <receiptPanel v-if="receipts" v-show="!editor" ref="receiptForm" v-model:busy="busy"
        :categories="categories" @edit="reviewReceipt" @notice="openReceipt" @remove="remove"
        @changed="refreshBills" @back="receipts = false" />
      <div v-if="editor && editorNotice && editor.id === editorNotice.id && editor.revision === editorNotice.revision"
        :key="editorNotice.revision" class="toolbar">
        <strong>{{ editorNotice.label }}</strong>
        <actionButton v-if="editorNotice.undoId" :disabled="busy" @click="editorNotice && openReceipt(editorNotice, true)">
          <icon-arrow-back-up :size="16" />撤销本笔
        </actionButton>
      </div>
      <handoff v-if="continuing" :item="continuing" @back="continuing = undefined" />
      <entryEditor v-else-if="editor" :key="[editor.id, editor.revision].join(':')" :item="editor" :busy="busy" :categories="categories"
        :initialChoices="incoming?.choices" :initialRemember="incoming?.remember" :screenshot="receiptPreview"
        :batch="!!incoming && incoming.rows.length > 1" @cancel="discard(cancel)" @defer="cancel"
        @remove="remove" @save="save" @choose="chooseWallets" />
      <walletEditor v-else-if="editingWallet" ref="walletForm" v-model:busy="busy" :wallet="editingWallet" :categories="categories"
        @cancel="editingWallet = undefined" @saved="walletSaved" @deleted="walletSaved()" />
      <categoryPanel v-else-if="classifying" ref="panel" v-model:busy="busy" v-model:deferred="deferred" :categories="categories"
        :suggestions="suggestions" :refresh="loadCategories" @changed="reload" @back="classifying = false" />
      <template v-else-if="incoming">
        <strong>{{ incoming.upload?.name || "确认快捷录入" }}</strong>
        <span v-if="incoming.matches.length">{{ incoming.upload ? "已有同一附件" : "时间冲突" }}：{{ incoming.matches.join("、") }}</span>
        <div v-for="(row, index) in incoming.rows" :key="index" class="toolbar">
          <span>{{ billLabel(row, categories) }} · {{ row.title }} {{ row.cents ? money(row.cents) : "" }}</span>
          <span v-if="incoming.remember">将记住此分类规则</span>
          <span v-if="incoming.choices?.length">已调整 {{ incoming.choices.length }} 个子钱包</span>
          <actionButton :disabled="busy" @click="editIncoming(index)">编辑</actionButton>
          <actionButton v-if="incoming.rows.length > 1" :disabled="busy" @click="incoming.rows.splice(index, 1)">移除</actionButton>
        </div>
        <footer>
          <actionButton :disabled="busy" @click="incoming = undefined">取消</actionButton>
          <actionButton variant="ink" :loading="busy" @click="saveIncoming">{{ incoming.upload ? "确认收纳" : "确认录入" }}</actionButton>
        </footer>
      </template>
      <template v-else-if="!receipts">
        <form class="toolbar" @submit.prevent="quick" @keydown="receiptShortcut">
          <textInput v-model="text" autofocus aria-label="一句话记录" placeholder="记一笔、写备忘或粘贴截图" :disabled="busy" />
          <input ref="collectionInput" type="file" accept=".png,.jpg,.jpeg,.gif,.webp,.heic,.heif,.txt,.md,.pdf,.wav,.m4a" hidden @change="pick" />
          <actionButton iconOnly aria-label="收纳截图或文件" :disabled="busy" @click="collectionInput?.click()"><icon-paperclip :size="18" /></actionButton>
          <dailyCapture :busy="busy" :previous="voice" @voice="voice = $event" @recording="recording = $event" @scan="acceptScan" />
          <actionButton nativeType="submit" variant="ink" :disabled="!text.trim()" :loading="busy">记录</actionButton>
          <actionButton variant="secondary" :disabled="busy || recording" :title="receiptHint"
            aria-keyshortcuts="Meta+Enter Control+Enter" @click="receipts = true">智能记账</actionButton>
          <actionButton variant="secondary" :disabled="busy" @click="create">新建</actionButton>
          <actionButton v-if="cloudShown" :disabled="busy" @click="cloudOpen = true">iCloud 同步</actionButton>
          <actionButton :disabled="busy" :aria-expanded="!!peers" @click="togglePeers">设备直连</actionButton>
        </form>
        <div v-if="voice" class="toolbar">
          <textInput v-model="voice" :disabled="recording || busy" type="textarea" :rows="3" aria-label="语音识别结果" />
          <actionButton :disabled="busy || recording" @click="change({ action: 'capture', kind: 'voice', text: voice, origin: 'voice' })">存入语音收集箱</actionButton>
          <actionButton :disabled="busy || recording" @click="previewQuick(voice, 'voice')">整理为记录</actionButton>
        </div>
        <div v-if="peers" class="toolbar">
          <span>设备直连由双方单独授权，交换全部生活记录与关联原件，含历史记录和后续删除。</span>
          <actionButton v-for="peer in peers" :key="peer.id" variant="secondary" :disabled="busy" @click="share(peer)">
            {{ peer.name }} · {{ peer.enabled ? "停止同步" : "开启同步" }}
          </actionButton>
        </div>
        <div class="toolbar">
          <actionButton variant="secondary" :disabled="busy || recording" @click="openCategories">
            分类与记忆
          </actionButton>
          <actionButton v-if="!reporting" :disabled="busy" :variant="walletMode ? 'ink' : 'secondary'" @click="toggleWallets">
            {{ walletMode ? "返回记录" : "钱包" }}
          </actionButton>
          <actionButton v-if="!walletMode" :variant="reporting ? 'ink' : 'secondary'" @click="toggleReport">{{ reporting ? "返回记录" : "日报与分析" }}</actionButton>
          <input v-if="reporting" type="date" v-model="date" min="1970-01-02" max="2099-12-30" aria-label="回顾日期" />
          <selectBox v-if="!reporting && !walletMode" v-model="kind" aria-label="记录分类">
            <selectOption value="all" label="全部记录" />
            <selectGroup v-for="section in sections" :key="section.label" :label="section.label">
              <selectOption v-for="key in section.types" :key="key" :value="key" :label="kinds[key]" />
            </selectGroup>
          </selectBox>
          <segmentedRadio v-if="!reporting" v-model="period" :options="periods" />
          <textInput v-if="!reporting && !walletMode" v-model="query" aria-label="查找生活记录" placeholder="输入关键词或 #标签" clearable />
          <actionButton v-if="walletMode" :disabled="busy || recording" variant="secondary" @click="newWallet">新建子钱包</actionButton>
          <actionButton v-if="selectedWallet" :disabled="busy || recording" variant="secondary" @click="editingWallet = selectedWallet">
            编辑钱包规则
          </actionButton>
          <actionButton iconOnly aria-label="刷新" @click="reload"><icon-refresh :size="16" /></actionButton>
        </div>
        <div v-if="walletMode" class="walletFilter" role="group" aria-label="选择钱包">
          <actionButton :variant="walletIds.length ? 'secondary' : 'ink'" :aria-pressed="!walletIds.length"
            :disabled="busy" @click="walletIds = []">主钱包</actionButton>
          <checkBox v-for="wallet in wallets" :key="wallet.id" :modelValue="walletIds.includes(wallet.id)"
            :disabled="busy" @change="selectWallet(wallet.id, $event)">
            {{ wallet.name }}{{ wallet.enabled ? "" : "（规则已停用）" }}
          </checkBox>
        </div>
        <div v-if="related" class="toolbar">
          <span>与「{{ related.title }}」关联</span>
          <actionButton @click="related = undefined">取消关联筛选</actionButton>
        </div>
        <lifeReport v-if="reporting && result?.report" :report="result.report" />
        <div v-else-if="result" class="totals">
          <strong v-if="walletMode">{{ walletIds.length > 1 ? "合并去重" : selectedWallet?.name || "主钱包" }}</strong>
          <span>收入 <b>{{ money(result.income) }}</b></span>
          <span>净支出 <b>{{ money(result.expense) }}</b></span>
          <span v-if="result.walletSummary">净收支 <b>{{ money(result.walletSummary.net) }}</b></span>
          <span v-if="result.budget">预算剩余 <b>{{ money(result.budget - result.expense) }}</b></span>
          <span>{{ result.total }} 条</span>
        </div>
        <div v-if="result?.pendingCount" class="toolbar" role="status">
          <span>待确认共 {{ result?.pendingCount }} 笔 · {{ money(result?.pendingCents ?? 0) }}</span>
          <span v-if="unknownAmounts">本页 {{ unknownAmounts }} 笔金额待核对</span>
          <actionButton variant="secondary" :disabled="busy" @click="nextPending">核对下一笔</actionButton>
          <actionButton :disabled="busy || recording" @click="receipts = true">查看全部待确认</actionButton>
        </div>
        <div class="records" :aria-busy="busy">
          <div v-for="item in result?.items" :key="item.id" class="record" :class="{ completed: item.done }">
            <actionButton v-if="canComplete(item)" iconOnly :aria-label="item.done ? '恢复' : '完成'" :disabled="busy" @click="complete(item)">
              <icon-circle-check v-if="item.done" :size="19" />
              <icon-circle v-else :size="19" />
            </actionButton>
            <button type="button" class="details" :disabled="busy" @click="editor = item">
              <span class="label"><icon-pin v-if="item.pinned" :size="14" />{{ item.conflict ? "冲突副本 · " : "" }}{{ item.title }}</span>
              <span class="meta">{{ info(item) }}</span>
            </button>
            <b v-if="item.code">{{ item.code }}</b>
            <b v-if="item.cents">{{ money(item.cents) }}</b>
            <actionButton v-if="isMacWindow && ['reminder', 'event'].includes(item.kind) && !item.done && !item.conflict"
              variant="secondary" :disabled="busy" @click="addToSystem(item)">添加到系统</actionButton>
            <actionButton v-if="item.group || item.tags?.length || item.link || item.asset || item.address" :disabled="busy" @click="findRelated(item)">关联</actionButton>
            <actionButton v-if="item.kind === 'subscription'" variant="secondary" :disabled="busy" @click="complete(item)">续费记账</actionButton>
            <actionButton v-if="item.kind === 'later'" variant="secondary" :disabled="busy" @click="continueWith(item)">继续处理</actionButton>
            <actionButton v-if="item.asset" iconOnly :aria-label="'下载' + item.asset.name" @click="downloadAsset(item)"><icon-paperclip :size="16" /></actionButton>
            <actionButton v-if="selectedWallet && !item.refundOf" :disabled="busy" @click="exclude(item)">移出子钱包</actionButton>
            <actionButton v-if="!walletMode || !walletIds.length" iconOnly :aria-label="'删除' + item.title"
              :disabled="busy" @click="remove(item)"><icon-trash :size="16" /></actionButton>
          </div>
        </div>
        <div v-if="result && result.total > size" class="pager">
          <actionButton :disabled="offset === 0" @click="offset -= size">上一页</actionButton>
          <span>{{ 1 + offset / size }} / {{ Math.ceil(result.total / size) }}</span>
          <actionButton :disabled="offset + size >= result.total" @click="offset += size">下一页</actionButton>
        </div>
        <input ref="fileInput" type="file" accept=".csv,.xlsx" hidden @change="loadBills" />
        <footer>
          <template v-if="!walletMode">
            <actionButton :disabled="busy" @click="fileInput?.click()">导入账单</actionButton>
            <actionButton v-for="format in ['csv', 'xlsx', 'ics']" :key="format" :disabled="busy" @click="download(format)">
              {{ format === "ics" ? "导出日历" : "导出 " + format.toUpperCase() }}
            </actionButton>
          </template>
          <actionButton v-if="result?.undoId" :disabled="busy" variant="secondary" @click="undo">撤销最近一批生活记录</actionButton>
        </footer>
      </template>
    </div>
  </modalDialog>
  <lifeCloud v-if="cloudOpen" @close="closeCloud" @changed="refreshPending = true" />
</template>

<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch, onBeforeUnmount } from "vue";
import { IconArrowBackUp, IconCircle, IconCircleCheck, IconPaperclip, IconPin, IconRefresh, IconTrash } from "@tabler/icons-vue";
import type {
  LifeCategory, LifeCategorySuggestion, LifeCommand, LifeEntry, LifeResult, LifeUpload, LifeWallet, LifeWalletChoice,
} from "@coda/contracts/clientPolicy";
import { downloadAsset, readBase64, saveDownload, suggestCollection, useCollection } from "./collect";
import textInput from "@coda/ui/textInput";
import actionButton from "@coda/ui/actionButton";
import checkBox from "@coda/ui/checkBox";
import modalDialog from "@coda/ui/modalDialog";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import selectGroup from "@coda/ui/selectGroup";
import segmentedRadio from "@coda/ui/segmentedRadio";
import { toast } from "@/components/ui/toast";
import { requestSystemNotificationPermission } from "@/lib/notifications";
import { isMacWindow } from "@/lib/platform";
import {
  billLabel, confirmLife, createLifeWriter, cycles, isBill, kinds, lifeError, lifeRequest, lifeStamp, listWallets,
  momentLabel, money, receiptNotices, requestedReceipt, sections, updateReceipts, type ReceiptNotice, type SavedWallet,
} from "./records";
import categoryPanel from "./categoryPanel.vue";
import receiptPanel from "./receiptPanel.vue";
import walletEditor from "./walletEditor.vue";
import dailyCapture from "./dailyCapture.vue";
import lifeReport from "./lifeReport.vue";
import lifeCloud from "./lifeCloud.vue";
import entryEditor from "./entryEditor.vue";
import handoff from "./handoff.vue";
import type { LifePeer } from "@coda/contracts/clientPolicy";

const emit = defineEmits<{ close: [] }>();
const periods = [{ label: "今日", value: "day" }, { label: "本月", value: "month" }, { label: "全部", value: "all" }];
const size = 50;
const kind = ref("all");
const period = ref("day");
const reporting = ref(false);
const date = ref(new Date(Date.now() - new Date().getTimezoneOffset() * 60000).toISOString().slice(0, 10));
const related = ref<LifeEntry>();
const walletMode = ref(false);
const walletIds = ref<string[]>([]);
const wallets = ref<SavedWallet[]>([]);
const editingWallet = ref<LifeWallet>();
const walletForm = ref<InstanceType<typeof walletEditor>>();
const selectedWallet = computed(() => walletMode.value && walletIds.value.length === 1
  ? wallets.value.find(wallet => wallet.id === walletIds.value[0]) : undefined);
function toggleWallets() {
  related.value = undefined;
  walletMode.value = !walletMode.value;
}
function selectWallet(id: string, include: boolean) {
  walletIds.value = include ? [...walletIds.value, id] : walletIds.value.filter(value => value !== id);
}
function newWallet() {
  editingWallet.value = { name: "", enabled: true, scope: "all", mode: "any", include: [], exclude: [] };
}
function walletSaved(id?: string) {
  editingWallet.value = undefined;
  walletIds.value = id ? [id] : [];
}
async function exclude(item: LifeEntry) {
  const wallet = selectedWallet.value;
  if (!wallet || item.refundOf || !await confirmLife("从「" + wallet.name + "」排除「" + item.title + "」及关联退款？主账会保留。", "移出")) return;
  await chooseWallets(item, [{ walletId: wallet.id, revision: wallet.revision, choice: "exclude" }]);
}
function chooseWallets(item: LifeEntry, walletChoices: LifeWalletChoice[]) {
  return change({ action: "walletChoose", items: [item], walletChoices });
}
function toggleReport() {
  related.value = undefined;
  reporting.value = !reporting.value;
}
function findRelated(item: LifeEntry) {
  walletMode.value = false;
  reporting.value = false;
  kind.value = "all";
  period.value = "all";
  query.value = "";
  related.value = item;
}
const editor = ref<LifeEntry>();
const receipts = ref(false);
const receiptForm = ref<InstanceType<typeof receiptPanel>>();
const receiptPreview = ref<string>();
const editorNotice = shallowRef<ReceiptNotice>();
function reviewReceipt(item: LifeEntry, preview?: string, notice?: ReceiptNotice) {
  editor.value = item;
  receiptPreview.value = preview;
  editorNotice.value = notice;
}
const receiptHint = "选择支付截图（" + (isMacWindow ? "Cmd" : "Ctrl") + " + Enter）";
async function receiptShortcut(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.repeat || event.key !== "Enter" || event.altKey || event.shiftKey
    || !(event.ctrlKey || event.metaKey) || recording.value || busy.value) return;
  event.preventDefault();
  receipts.value = true;
  await nextTick();
  receiptForm.value?.pick();
}
const fileInput = ref<HTMLInputElement>();
const classifying = ref(false);
const panel = ref<InstanceType<typeof categoryPanel>>();
const categories = ref<LifeCategory[]>([]);
const suggestions = ref<LifeCategorySuggestion[]>([]);
const deferred = ref<string[]>([]);
let categorySequence = 0;
let categoryStamp: string | undefined;
async function loadCategories() {
  const current = ++categorySequence;
  try {
    const data = await lifeRequest({ action: classifying.value ? "categories" : "categoryOptions" });
    if (current !== categorySequence) return;
    categoryStamp = data.stamp;
    categories.value = data.categories ?? [];
    suggestions.value = data.categorySuggestions ?? [];
  } catch (e) { if (current === categorySequence) lifeError(e); }
}
void loadCategories();
function openCategories() {
  classifying.value = true;
  void loadCategories();
}
const title = computed(() => {
  if (editingWallet.value) return editingWallet.value.id ? "编辑子钱包" : "新建子钱包";
  if (classifying.value) return "分类与记忆";
  if (receipts.value && !editor.value) return "智能记账";
  if (editor.value?.pending) return "确认账单";
  return editor.value ? (editor.value.id ? "编辑记录" : "新建记录") : "生活";
});
const query = ref("");
const text = ref("");
const voice = ref("");
const recording = ref(false);
const busy = ref(false);
const cloudOpen = ref(false);
// iCloud 只对宿主核对过的 Apple 设备开放。查不到状态时沿用上次结果，首次就失败则先显示，避免已开启的人找不到关闭入口。
const cloudShown = ref<boolean>();
async function checkCloud() {
  if (!isMacWindow) return;
  try {
    const { cloudStatus } = await lifeRequest({ action: "cloudStatus" });
    cloudShown.value = !!cloudStatus && (cloudStatus.icloudVisible || cloudStatus.settings.provider !== "off");
  } catch { cloudShown.value ??= true; }
}
void checkCloud();
const peers = ref<LifePeer[]>();
const continuing = ref<LifeEntry>();
const collectionInput = ref<HTMLInputElement>();
const incoming = ref<{
  rows: LifeEntry[]; upload?: LifeUpload; matches: string[]; origin?: string; remember?: boolean; choices?: LifeWalletChoice[];
}>();
function acceptScan(rows: LifeEntry[], upload: LifeUpload) {
  incoming.value = { rows, upload, matches: [] };
}
let editing = 0;
async function collectAttachment(file: File) {
  busy.value = true;
  try { incoming.value = await suggestCollection(file); }
  finally { busy.value = false; }
}
const collect = useCollection(() => {
  if (cloudOpen.value || busy.value || editor.value || incoming.value || continuing.value || classifying.value || editingWallet.value) return;
  return receipts.value ? receiptForm.value?.receive : collectAttachment;
});
function pick() {
  const input = collectionInput.value;
  if (!input?.files?.length) return;
  void collect(input.files[0]);
  input.value = "";
}
function editIncoming(index: number) {
  editing = index;
  editor.value = incoming.value?.rows[index];
}
const result = ref<LifeResult>();
const reviewed = new WeakSet<LifeEntry>();
let currentList: LifeCommand | undefined;
async function nextPending() {
  if (busy.value || !currentList) return;
  const current = sequence;
  try {
    const data = await lifeRequest({ ...currentList, offset: 0, limit: 1, pending: true });
    if (sequence !== current || busy.value || editor.value) return;
    if (data.items.length) editor.value = data.items[0];
    else await reload();
  } catch (e) { lifeError(e); }
}
const pending = computed(() => result.value?.items.filter(item => item.pending && !item.conflict) ?? []);
const unknownAmounts = computed(() => pending.value.filter(item => !item.cents).length);
const offset = ref(0);
let sequence = 0;
const write = createLifeWriter();

// 通知可能早于异步挂载的生活页到达，也可能在另一张截图提交期间到达。
watch([requestedReceipt, busy], ([notice, waiting]) => {
  if (!notice || waiting) return;
  requestedReceipt.value = undefined;
  void openReceipt(notice);
}, { immediate: true });

async function lookupReceipt(notice: ReceiptNotice) {
  const result = await lifeRequest({ action: "list", query: notice.id });
  const item = result.items.find(row => row.id === notice.id);
  if (!item) {
    receiptNotices.value = receiptNotices.value.filter(row => row.id !== notice.id);
    if (editorNotice.value?.id === notice.id) editorNotice.value = undefined;
    throw new Error("这笔账单已不可用，请刷新记录");
  }
  return { item, canUndo: !!notice.undoId && result.undoId === notice.undoId && item.revision === notice.revision };
}

async function openReceipt(notice: ReceiptNotice, undo = false) {
  if (busy.value) return;
  if (incoming.value || continuing.value || classifying.value || editingWallet.value || recording.value || receiptForm.value?.dirty) {
    toast.info("请先完成当前操作，再到「生活 → 智能记账」查看" + notice.label);
    return;
  }
  busy.value = true;
  try {
    let { item, canUndo } = await lookupReceipt(notice);
    if (undo && canUndo && notice.undoId) {
      const detail = [item.title, momentLabel(item.at), item.cents && money(item.cents)].filter(Boolean).join(" · ");
      if (!await confirmLife("撤销「" + detail + "」及子钱包关联和分类反馈？"
        + (editor.value ? "本笔未保存的编辑也会放弃。" : "") + "已开启生活同步的设备也会收到变更。", "撤销本笔")) return;
      try {
        // 宿主在写事务中再次核对原批次、账单和修订，不能改用列表中的最近批次。
        const command = { action: "undo", text: notice.undoId, items: [item] };
        updateReceipts(command, await write(command));
        cancel();
        toast.success("已撤销本笔记账");
        void receiptForm.value?.updated();
        refreshBills();
        return;
      } catch (error) {
        lifeError(error);
        ({ item, canUndo } = await lookupReceipt(notice));
      }
    }
    const same = editor.value?.id === item.id && editor.value?.revision === item.revision;
    if (editor.value && !same && !await confirmLife("放弃当前未保存的编辑，打开通知中的账单？", "打开原账")) return;
    receipts.value = true;
    reviewReceipt(item, same ? receiptPreview.value : undefined, canUndo ? notice : undefined);
    if (!canUndo && notice.undoId) toast.info("账单或撤销批次已变化，请核对原账");
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}

const canComplete = (item: LifeEntry) => ["reminder", "event", "later", "deadline", "parking", "shopping", "parcel"].includes(item.kind);
async function complete(item: LifeEntry) {
  if (item.kind === "subscription" && !await confirmLife("记录本期支出 " + money(item.cents ?? 0) + " 并推进到下次续费？", "记账")) return;
  await change({ action: "complete", items: [item] });
}
async function addToSystem(item: LifeEntry) {
  const target = item.kind === "event" ? "日历" : "提醒事项";
  if (!await confirmLife("将「" + item.title + "」复制到系统" + target + "？", "添加")) return;
  busy.value = true;
  try {
    await write({ action: "copyAgenda", items: [item] });
    toast.success("已添加到系统" + target);
  } catch (e) { lifeError(e); }
  finally { busy.value = false; }
}
async function togglePeers() {
  if (peers.value) { peers.value = undefined; return; }
  try {
    const result = await lifeRequest({ action: "peers" });
    if (!result.peers?.length) { toast.info("请先在设备互联中批准手机绑定"); return; }
    peers.value = result.peers;
  } catch (e) { lifeError(e); }
}
async function share(peer: LifePeer) {
  const message = peer.enabled ? "停止直连后，两端保留已有记录和原件。" : "手机端也开启后，双向交换全部生活记录和原件，包括换号前留在本机的内容。后续删除也会同步。";
  if (!await confirmLife(peer.name + " · " + message, peer.enabled ? "停止" : "开启")) return;
  busy.value = true;
  try {
    peers.value = (await write({ action: "peers", peer: peer.id, enabled: !peer.enabled })).peers;
  } catch (e) { lifeError(e); }
  finally { busy.value = false; }
}
function info(item: LifeEntry) {
  return [item.pending && item.receiptIssue, billLabel(item, categories.value, result.value?.items), item.address, item.account, item.destination, momentLabel(item.at),
    item.until && "至 " + momentLabel(item.until),
    item.cycle && cycles[item.cycle], item.source, ...(item.tags ?? [])].filter(Boolean).join(" · ");
}
function refreshBills() {
  void loadCategories();
  void reload();
}
const refreshPending = ref(false);
function closeCloud() {
  cloudOpen.value = false;
  refreshPending.value = true;
  void checkCloud();
}
// 首次合并可能晚于关闭设置。复用提醒请求的账本修订，编辑结束后再刷新。
watch(lifeStamp, stamp => {
  if (stamp !== result.value?.stamp || stamp !== categoryStamp) refreshPending.value = true;
});
watch(() => refreshPending.value && !busy.value && !recording.value && !editor.value && !editingWallet.value
  && !incoming.value && !continuing.value && !classifying.value && !receipts.value, ready => {
  if (!ready) return;
  refreshPending.value = false;
  refreshBills();
});
async function reload() {
  const current = ++sequence;
  if (reporting.value || result.value?.report || walletMode.value || result.value?.walletSummary) result.value = undefined;
  if (reporting.value && !date.value) return;
  const start = new Date();
  start.setHours(0, 0, 0, 0);
  if (period.value === "month") start.setDate(1);
  const end = new Date(start);
  if (period.value === "month") end.setMonth(end.getMonth() + 1);
  else end.setDate(end.getDate() + 1);
  try {
    if (walletMode.value) {
      const list = await listWallets();
      if (current !== sequence) return;
      wallets.value = list;
      const available = walletIds.value.filter(id => list.some(wallet => wallet.id === id));
      if (available.length !== walletIds.value.length) {
        walletIds.value = available;
        toast.info("子钱包列表已变化，已更新选择");
        return;
      }
    }
    const page = { offset: offset.value, limit: size };
    const range = period.value === "all" ? {} : { start: start.getTime(), end: end.getTime() };
    const request: LifeCommand = reporting.value ? {
      action: "report", start: date.value ? new Date(date.value + "T12:00:00").getTime() : Date.now(),
      ...page,
    } : walletMode.value ? {
      action: "walletView", walletIds: walletIds.value, ...page, ...range,
    } : {
      action: related.value ? "related" : "list", text: related.value?.id,
      query: query.value, kind: kind.value === "all" ? undefined : kind.value,
      offset: offset.value, limit: size,
      ...(period.value === "all" ? {} : { start: start.getTime(), end: end.getTime() }),
    };
    const data = await lifeRequest(request);
    if (current !== sequence) return;
    currentList = request;
    if (offset.value && offset.value >= data.total) offset.value = 0;
    else result.value = data;
  } catch (e) { if (current === sequence) lifeError(e); }
}
watch(kind, value => { if (value !== "all" && !sections[0].types.includes(value)) period.value = "all"; });
watch(query, value => { if (value && !related.value) period.value = "all"; });
watch([kind, period, query, date, reporting, related, walletMode, walletIds], () => {
  if (offset.value) offset.value = 0;
  else void reload();
}, { immediate: true });
watch(offset, reload);
window.addEventListener("focus", reload);
onBeforeUnmount(() => window.removeEventListener("focus", reload));

function create() {
  editor.value = { kind: walletMode.value || kind.value === "all" ? "expense" : kind.value, title: "", at: Date.now() };
}
function cancel() {
  editor.value = undefined;
  editorNotice.value = undefined;
  receiptPreview.value = undefined;
  if (incoming.value && !incoming.value.upload && incoming.value.rows.length === 1) incoming.value = undefined;
}
async function continueWith(item: LifeEntry) {
  if ((text.value || voice.value) && !await confirmLife("继续到其他模块会放弃当前未提交的快捷录入。", "放弃并继续")) return;
  continuing.value = item;
}
async function discard(done: () => void) {
  if (busy.value) return;
  if ((!editor.value && !text.value && !incoming.value && !voice.value && !panel.value?.editing
    && !walletForm.value?.dirty && !receiptForm.value?.dirty)
    || await confirmLife("放弃未保存的内容？", "放弃")) done();
}
async function change(command: LifeCommand) {
  if (busy.value) return;
  busy.value = true;
  try {
    const result = await write(command);
    if (command.origin === "voice") voice.value = "";
    else if (command.action === "capture" || (incoming.value && !incoming.value.upload)) text.value = "";
    incoming.value = undefined;
    cancel();
    updateReceipts(command, result);
    void receiptForm.value?.updated();
    if (result.conflicts.length && command.items?.some(row => isBill(row.kind))) toast.warning(result.conflicts.join("、"));
    else if (result.conflicts.length) toast.warning("日程已保存，时间冲突：" + result.conflicts.join("、"));
    else if (command.action === "delete" && command.items?.[0]?.pending) toast.success("已丢弃待确认账单");
    else if (result.items.some(row => row.pending)) toast.info("已保留待确认账单");
    else toast.success(command.action === "capture" ? "已记录 " + result.items.length + " 条" : "已更新");
    if (result.items.some(item => item.alert != null || item.kind === "reminder")) {
      if (await requestSystemNotificationPermission() === "granted") {
        await write({ action: "refreshReminders" }).catch(() => toast.warning("提醒已保存，请核对系统通知"));
      } else {
        toast.warning("系统通知未开启，请在生活页面查看提醒");
      }
    }
    await reload();
  } catch (e) { lifeError(e); }
  finally { busy.value = false; }
}
function quick() {
  if (text.value.trim()) void previewQuick(text.value, undefined, walletMode.value || reporting.value || kind.value === "all" ? undefined : kind.value);
}
async function previewQuick(input: string, origin?: string, kind?: string) {
  if (busy.value) return;
  busy.value = true;
  try {
    const preview = await lifeRequest({ action: "preview", text: input, kind, origin });
    if (preview.items.some(row => isBill(row.kind))) {
      incoming.value = { rows: preview.items, matches: preview.conflicts, origin };
      if (preview.items.length === 1) editIncoming(0);
      return;
    }
  } catch (e) { lifeError(e); return; }
  finally { busy.value = false; }
  await change({ action: "capture", text: input, kind, origin });
}
function saveIncoming() {
  const batch = incoming.value;
  if (!batch) return;
  const confirmedRows = batch.rows.flatMap((row, index) => reviewed.has(row) ? [index] : []);
  const single = batch.rows.length === 1 && confirmedRows.length === 1;
  void change({
    action: "save", items: batch.rows, upload: batch.upload, origin: batch.origin,
    confirmed: single || undefined, remember: single && batch.remember || undefined,
    confirmedRows: single || !confirmedRows.length ? undefined : confirmedRows,
    walletChoices: single && batch.choices?.length ? batch.choices : undefined,
  });
}
function save(entry: LifeEntry, remember: boolean, choices: LifeWalletChoice[]) {
  const batch = incoming.value;
  if (batch && (batch.upload || batch.rows.length > 1)) {
    batch.rows[editing] = entry;
    if (isBill(entry.kind) && !entry.pending) reviewed.add(batch.rows[editing]);
    batch.remember = remember;
    batch.choices = choices;
    cancel();
    return;
  }
  void change({
    action: "save", items: [entry], origin: batch?.origin, confirmed: isBill(entry.kind) && !entry.pending || undefined,
    remember: remember || undefined, walletChoices: choices.length ? choices : undefined,
  });
}
async function remove(item: LifeEntry) {
  if (item.pending && item.id) {
    busy.value = true;
    const discard = await confirmLife("丢弃「" + item.title + "」这笔待确认账单及其关联？已开启生活同步的设备也会收到删除。", "丢弃");
    busy.value = false;
    if (discard) await change({ action: "delete", items: [item] });
    return;
  }
  const effect = isBill(item.kind) ? "所有子钱包引用和分类反馈将一并移除。已开启生活同步的设备也会收到删除。" : "";
  if (await confirmLife("删除「" + item.title + "」？" + effect, "删除")) await change({ action: "delete", items: [item] });
}
async function undo() {
  const id = result.value?.undoId;
  if (id && await confirmLife("撤销最近一批生活记录、子钱包关联和分类反馈？已开启生活同步的设备也会收到变更。", "撤销")) {
    await change({ action: "undo", text: id });
  }
}
async function download(format: string) {
  try {
    const { file } = await lifeRequest({ action: "export", format });
    if (!file) throw new Error("未能读取导出文件");
    saveDownload(file, (format === "ics" ? "日历." : "账本.") + format);
  } catch (e) { lifeError(e); }
}
async function loadBills() {
  const file = fileInput.value?.files?.[0];
  if (!file || !fileInput.value) return;
  fileInput.value.value = "";
  try {
    if (file.size > 3 * 1024 * 1024) throw new Error("导入文件最多 3 MB");
    const text = await readBase64(file);
    const format = file.name.split(".").pop()?.toLowerCase();
    const preview = await lifeRequest({ action: "importPreview", format, text });
    const message = "导入 " + preview.total + " 条账单，其中疑似重复 " + preview.conflicts.length + " 条。";
    if (await confirmLife(message, "全部导入")) await change({ action: "save", items: preview.items, origin: "import" });
  } catch (e) { lifeError(e); }
}
</script>

<style scoped lang="scss">
.lifePage {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  max-height: 70dvh;
  overflow: auto;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);

  .toolbar, .totals, .walletFilter, .pager, footer {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    flex-wrap: wrap;
  }

  .toolbar {
    > .textInput { flex: 1; min-width: 150px; }
    > .selectBox { width: 130px; }
  }
  .walletFilter {
    gap: var(--uiSpace12);
    max-height: 20dvh;
    overflow: auto;
    flex-shrink: 0;
    overflow-wrap: anywhere;
    .checkBox { min-height: var(--uiControlSm); min-width: 0; }
  }

  .totals {
    overflow-wrap: anywhere;
    padding: var(--uiSpace12) var(--uiSpace16);
    background: var(--uiFillDefault);
    border-radius: var(--uiRadiusControl);
    gap: var(--uiSpace16);
    color: var(--uiTextSecondary);
    b { color: var(--uiTextPrimary); font-variant-numeric: tabular-nums; }
    span:last-child { margin-inline-start: auto; }
  }

  .records {
    overflow: auto;
    min-height: 120px;

    .record {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8);
      border-radius: var(--uiRadiusControl);
      &:hover { background: var(--uiFillDefault); }
      &.completed .label { text-decoration: line-through; color: var(--uiTextSecondary); }

      .details {
        display: grid;
        flex: 1 1 180px;
        min-width: 0;
        gap: var(--uiSpace4);
        background: transparent;
        color: inherit;
        text-align: start;
        border: 0;
        cursor: pointer;
        font: inherit;
        &:focus-visible { background: var(--uiFocusPlate); }

        span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
        .label { font-size: var(--uiFontBody); }
        .meta { color: var(--uiTextSecondary); }
      }
    }
  }

  .pager { justify-content: center; }
  footer { justify-content: end; }
}
</style>
