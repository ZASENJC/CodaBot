<template>
  <section class="receiptPanel">
    <div class="row">
      <actionButton size="medium" variant="secondary" :disabled="busy" @click="back">返回生活</actionButton>
      <input ref="fileInput" type="file" :accept="extensions.join(',')" hidden @change="selectFile" />
      <actionButton v-if="!upload" size="medium" variant="ink" :disabled="busy || !settings" @click="pick">
        选择支付截图
      </actionButton>
      <span v-if="!upload">也可粘贴或拖入一张截图，交给本机识别。</span>
      <actionButton iconOnly aria-label="刷新设置与待确认账单" :disabled="busy" :loading="loading" @click="refresh">
        <icon-refresh :size="16" />
      </actionButton>
    </div>
    <div v-if="settings" class="row" role="group" aria-label="截图记账设置">
      <label v-for="option in options" :key="option.key">
        <toggleSwitch :modelValue="settings[option.key]" :disabled="busy" :aria-label="option.label"
          @change="updateSetting(option.key, $event)" />{{ option.label }}
      </label>
      <span>{{ settings.automatic ? "仅通过校准的版式可自动入账。当前截图需逐笔确认。" : "每笔由本人确认后入账。" }}</span>
    </div>
    <div v-if="recognizing" class="row" role="status"><spinnerIcon />正在识别截图</div>
    <div v-else-if="upload" class="supplement">
      <img v-if="preview" :src="preview" alt="本次支付截图" @error="preview = ''" />
      <div class="fields">
        <strong>{{ upload.name }}</strong>
        <span v-if="issue" role="alert">{{ issue }}</span>
        <label>补全截图文字
          <textInput v-model="text" type="textarea" :rows="5" :disabled="busy" />
        </label>
        <span>按截图分行填写交易状态、实付或实收金额、商户、用途、时间和交易单号。</span>
        <div class="row">
          <actionButton size="medium" :disabled="busy" @click="cancelUpload">取消本次识别</actionButton>
          <actionButton size="medium" variant="ink" :disabled="busy" @click="recognize()">
            {{ text.trim() ? "用补全的文字识别" : "重新识别截图" }}
          </actionButton>
        </div>
      </div>
    </div>
    <template v-else>
      <div v-if="receiptNotices.length" class="notices" role="region" aria-label="本次运行的记账通知">
        <div v-for="notice in receiptNotices" :key="notice.revision" class="row notice" role="group" :aria-label="notice.label">
          <strong>{{ notice.label }}{{ settings?.hideAmount === false && notice.amount ? " · " + notice.amount : "" }}</strong>
          <actionButton variant="secondary" :disabled="busy" @click="emit('notice', notice)">
            {{ notice.pending ? "核对本笔" : "修改分类与子钱包" }}
          </actionButton>
          <actionButton v-if="notice.undoId" :disabled="busy" @click="emit('notice', notice, true)">
            <icon-arrow-back-up :size="16" />撤销本笔
          </actionButton>
        </div>
      </div>
      <strong v-if="page">待确认 · {{ page.total }} 笔</strong>
      <div v-if="page?.items.length" :key="offset" class="candidates" :aria-busy="loading">
        <div v-for="item in page.items" :key="item.id" class="row candidate">
          <div class="summary">
            <strong>{{ item.title }} · {{ item.cents ? money(item.cents) : "金额待核对" }}</strong>
            <span>{{ details(item) }}</span>
            <span v-if="item.receiptIssue">{{ item.receiptIssue }}</span>
          </div>
          <actionButton v-if="item.asset" iconOnly :aria-label="'下载' + item.asset.name" @click="downloadAsset(item)">
            <icon-paperclip :size="16" />
          </actionButton>
          <actionButton :disabled="busy || loading" variant="secondary" @click="emit('edit', item)">核对</actionButton>
          <actionButton :disabled="busy || loading" variant="danger" @click="emit('remove', item)">
            <icon-trash :size="16" />丢弃
          </actionButton>
        </div>
      </div>
      <div v-if="page && page.total > limit" class="row pager">
        <actionButton :disabled="busy || loading || !offset" @click="load(offset - limit)">上一页</actionButton>
        <span>{{ 1 + offset / limit }} / {{ Math.ceil(page.total / limit) }}</span>
        <actionButton :disabled="busy || loading || offset + limit >= page.total" @click="load(offset + limit)">下一页</actionButton>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { IconArrowBackUp, IconPaperclip, IconRefresh, IconTrash } from "@tabler/icons-vue";
import type { LifeCategory, LifeEntry, LifeReceiptSettings, LifeResult, LifeUpload } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import spinnerIcon from "@coda/ui/spinnerIcon";
import textInput from "@coda/ui/textInput";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { toast } from "@/components/ui/toast";
import { downloadAsset, readBase64 } from "./collect";
import {
  billLabel, confirmLife, createLifeWriter, lifeError, lifeRequest, momentLabel, money,
  notifyReceipt, receiptNotices, type ReceiptNotice,
} from "./records";

const props = defineProps<{ categories: LifeCategory[] }>();
const busy = defineModel<boolean>("busy", { required: true });
const emit = defineEmits<{
  back: []; edit: [item: LifeEntry, preview?: string, notice?: ReceiptNotice]; remove: [item: LifeEntry];
  changed: []; notice: [notice: ReceiptNotice, undo?: boolean];
}>();
const options: { key: keyof LifeReceiptSettings; label: string }[] = [
  { key: "automatic", label: "自动记账" },
  { key: "hideAmount", label: "通知隐藏金额" },
  { key: "keepImage", label: "保留截图原件" },
];
const settings = ref<LifeReceiptSettings>();
const write = createLifeWriter();
let settingsSequence = 0;

async function readSettings() {
  const result = await lifeRequest({ action: "receiptSettings" });
  if (!result.receiptSettings) throw new Error("无法读取智能记账设置");
  return result.receiptSettings;
}

async function updateSetting(key: keyof LifeReceiptSettings, value: boolean) {
  if (busy.value) return;
  busy.value = true;
  ++settingsSequence;
  try {
    if (key === "keepImage" && value && !await confirmLife(
      "后续截图可能包含完整交易信息。原件将作为账单附件保存，并按已有同步授权传输。", "保留原件",
    )) return;
    const latest = await readSettings();
    const result = await write({ action: "receiptSettings", receiptSettings: { ...latest, [key]: value } });
    if (!result.receiptSettings) throw new Error("请刷新核对智能记账设置");
    settings.value = result.receiptSettings;
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}

const limit = 30;
const offset = ref(0);
const page = ref<LifeResult>();
const loading = ref(false);
let sequence = 0;
function details(item: LifeEntry) {
  return [momentLabel(item.at), item.channel, item.account, billLabel(item, props.categories)].filter(Boolean).join(" · ");
}
async function load(start: number) {
  const current = ++sequence;
  loading.value = true;
  try {
    const result = await lifeRequest({ action: "list", pending: true, offset: start, limit });
    if (current !== sequence) return;
    if (start && start >= result.total) {
      await load(Math.max(0, Math.floor((result.total - 1) / limit) * limit));
      return;
    }
    offset.value = start;
    page.value = result;
  } catch (error) {
    if (current === sequence) {
      page.value = undefined;
      lifeError(error);
    }
  } finally {
    if (current === sequence) loading.value = false;
  }
}
async function refresh() {
  if (busy.value) return;
  void load(offset.value);
  const current = ++settingsSequence;
  try {
    const latest = await readSettings();
    if (current === settingsSequence) settings.value = latest;
  } catch (error) {
    if (current === settingsSequence) lifeError(error);
  }
}
void refresh();
window.addEventListener("focus", refresh);
onBeforeUnmount(() => {
  ++sequence;
  ++settingsSequence;
  window.removeEventListener("focus", refresh);
});

const extensions = [".png", ".jpg", ".jpeg", ".webp", ".gif", ".heic", ".heif"];
const fileInput = ref<HTMLInputElement>();
const recognizing = ref(false);
const upload = ref<LifeUpload>();
const preview = ref("");
const text = ref("");
const issue = ref("");
const dirty = computed(() => !!upload.value);
let submit = createLifeWriter();

function pick() {
  if (!busy.value && !upload.value) fileInput.value?.click();
}
function selectFile() {
  const input = fileInput.value;
  const file = input?.files?.[0];
  if (!input || !file) return;
  input.value = "";
  void receive(file);
}
async function receive(file: File) {
  if (busy.value) return;
  if (upload.value) { toast.info("请先完成或取消本次识别"); return; }
  if (!extensions.some(ext => file.name.toLowerCase().endsWith(ext))) {
    // 部分系统剪贴板只提供图片类型。
    const extension = extensions.find(ext => file.type === "image/" + ext.slice(1));
    if (!extension) { toast.warning("智能记账只接收支付截图"); return; }
    file = new File([file], "截图" + extension, { type: file.type });
  }
  await recognize(file);
}
function clearUpload() {
  upload.value = undefined;
  preview.value = text.value = issue.value = "";
  submit = createLifeWriter();
}
async function cancelUpload() {
  if (!text.value.trim() || await confirmLife("放弃本次截图和未提交的文字？", "放弃")) clearUpload();
}
async function back() {
  if (!dirty.value || await confirmLife("放弃本次截图和未提交的文字？", "放弃")) emit("back");
}

async function recognize(file?: File) {
  if (busy.value) return;
  busy.value = true;
  recognizing.value = true;
  ++settingsSequence;
  issue.value = "";
  try {
    if (file) {
      const content = await readBase64(file);
      upload.value = { name: file.name, content };
      const extension = file.name.split(".").pop()?.toLowerCase();
      preview.value = "data:image/" + (extension === "jpg" ? "jpeg" : extension) + ";base64," + content;
    }
    if (!upload.value) return;
    settings.value = await readSettings();
    const result = await submit({ action: "receipt", upload: upload.value, text: text.value.trim() || undefined });
    const item = result.items[0];
    if (!item || (result.conflicts.length && !item.pending)) {
      issue.value = result.conflicts.length ? result.conflicts.join("、") : "未返回新账单，请核对记录或补全截图文字。";
      return;
    }
    if (result.items.length !== 1) throw new Error("请刷新账本核对本次记账结果");
    const showAmount = !settings.value.hideAmount && result.receiptSettings?.hideAmount === false;
    if (result.receiptSettings) settings.value = result.receiptSettings;
    const notice = notifyReceipt(item, result.undoId, showAmount);
    if (item.pending) {
      if (!item.receiptIssue && result.conflicts.length) toast.warning(result.conflicts.join("、"));
      emit("edit", item, preview.value, notice);
    }
    clearUpload();
    void load(0);
    emit("changed");
  } catch (error) {
    if (upload.value) issue.value = error instanceof Error ? error.message : "无法识别截图，请补全文字";
    else lifeError(error);
  } finally {
    recognizing.value = false;
    busy.value = false;
  }
}

defineExpose({ pick, receive, dirty, updated: () => load(offset.value) });
</script>

<style scoped lang="scss">
.receiptPanel {
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: var(--uiSpace16);
  overflow: auto;
  overflow-wrap: anywhere;

  .row, .row label {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
  .row > span, .fields > span, .summary span { color: var(--uiTextSecondary); }
  .row > span { flex: 1 1 180px; }
  .notices {
    flex-shrink: 0;
    max-height: 24dvh;
    overflow: auto;
    .notice + .notice { margin-block-start: var(--uiSpace8); }
  }
  .notice, .supplement {
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    strong { margin-inline-end: auto; }
  }
  .supplement {
    display: flex;
    flex-wrap: wrap;
    align-items: start;
    gap: var(--uiSpace16);
    img {
      max-width: min(100%, 260px);
      max-height: 45dvh;
      object-fit: contain;
    }
    .fields {
      flex: 1 1 240px;
      min-width: 0;
      display: grid;
      gap: var(--uiSpace8);
      label { display: grid; gap: var(--uiSpace6); }
    }
  }
  .candidates {
    overflow: auto;
    min-height: 100px;
    .candidate {
      padding-block: var(--uiSpace8);
      .summary {
        display: grid;
        gap: var(--uiSpace4);
        flex: 1 1 220px;
        min-width: 0;
      }
    }
  }
  .pager { justify-content: center; span { flex: none; } }
}
</style>
