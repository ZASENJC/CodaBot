<template>
  <modalDialog :modelValue="true" class="workDialog" width="560px" :title="title"
    :beforeClose="close" @close="dismiss">
    <div class="lifeCloud" :aria-busy="busy">
      <inlineAlert v-if="failure" type="error" showIcon>{{ failure }}</inlineAlert>
      <span v-if="progress || notice" role="status">{{ progress || notice }}</span>
      <template v-if="status && shown">
        <div ref="summary" class="summary" tabindex="-1">
          <strong>{{ preview ? "目标渠道" : "当前渠道" }} · {{ providerName(shown.settings.provider) }}</strong>
          <span v-if="shown.account">账户 · {{ shown.account }}</span>
          <span v-if="!preview && status.lastSync">上次同步 · {{ momentLabel(status.lastSync) }}</span>
        </div>
        <inlineAlert v-if="shown.warning" type="warning" showIcon>
          {{ preview ? "生成预览时" : "上次查询时" }}，{{ shown.warning }}
        </inlineAlert>
        <template v-if="page">
          <p v-if="!decision">第 {{ page.offset + 1 }} 至 {{ page.offset + page.items.length }} 项，共 {{ status.conflicts }} 项。冲突中的规则已暂停自动套用。</p>
          <div v-for="row in decision ? [decision.row] : page.items" :key="row.token"
            class="scope" role="group" :aria-label="conflictLabel(row)">
            <strong>{{ conflictLabel(row) }}</strong>
            <span>本机 · {{ row.local.summary }}</span>
            <span>云端 · {{ row.remote.summary }}</span>
            <div v-if="!decision" class="choices">
              <actionButton size="medium" variant="secondary" :disabled="busy" @click="choose(row, 'local')">保留本机</actionButton>
              <actionButton size="medium" variant="secondary" :disabled="busy" @click="choose(row, 'remote')">采用云端</actionButton>
            </div>
          </div>
          <inlineAlert v-if="decision" type="warning" showIcon>{{ decision.effect }}</inlineAlert>
        </template>
        <inlineAlert v-else-if="shown.conflicts" type="warning" showIcon>
          有 {{ shown.conflicts }} 项同步冲突待处理
          <actionButton v-if="!preview && action === 'sync'" size="medium" :disabled="busy" @click="showConflicts(0)">
            查看冲突
          </actionButton>
        </inlineAlert>
        <template v-if="preview">
          <p v-if="switching">确认后停止与{{ providerName(status.settings.provider) }}收发，旧渠道保留已有副本。</p>
          <p>{{ previewHint }}</p>
          <p>双向合并以下类别的全部历史，含停用期间的变更和换号前留在本机的内容。已有副本可能同步回来，后续删除也会同步。</p>
          <div v-for="row in preview.rows" :key="row.scope" class="scope">
            <strong>{{ row.label }}</strong>
            <span>本机 {{ row.localCount }} 项 · 云端 {{ row.remoteCount }} 项
              <template v-if="row.scope === 'attachments'"> · 预计传输 {{ sizeLabel(row.bytes) }}</template>
            </span>
            <p>{{ row.description }}</p>
            <span v-for="(detail, index) in row.details" :key="index">{{ detail }}</span>
          </div>
          <p v-if="removed.length">同时停止收发{{ removed.join("、") }}，清除对应待发任务，保留已有副本。</p>
        </template>
        <template v-else-if="!page">
          <segmentedRadio v-model="draft.provider" :options="providers" :disabled="busy" aria-label="云同步渠道" @change="clearFeedback" />
          <p v-if="icloudVisible && !status.icloudAvailable">iCloud 暂时不可用。</p>
          <p v-if="status.settings.provider === 'icloud' && !icloudVisible">原渠道不可用，可关闭云同步或切换渠道。</p>
          <p v-if="needsLogin">请先登录 Coda 云账户，再刷新状态。</p>
          <div v-if="draft.provider !== 'off'" role="group" aria-label="同步内容">
            <div v-for="item in categories" :key="item.key" class="scope">
              <checkBox v-model="draft[item.key]" :disabled="busy || (unavailable && !status.settings[item.key])"
                :aria-describedby="id + item.key" @change="clearFeedback">
                {{ item.label }}
              </checkBox>
              <p :id="id + item.key">{{ item.description }}</p>
            </div>
          </div>
          <p v-if="action === 'preview'">{{ previewHint }}</p>
          <p>设备直连由双方单独授权，交换全部生活记录与关联原件，含历史记录和后续删除。</p>
        </template>
      </template>
    </div>
    <template #footer>
      <div class="dialogActions">
        <template v-if="decision">
          <actionButton size="medium" variant="secondary" :disabled="busy" @click="cancelChoice">取消</actionButton>
          <actionButton size="medium" variant="danger" :disabled="busy" @click="resolve">确认{{ decision.label }}</actionButton>
        </template>
        <template v-else-if="page && status">
          <actionButton size="medium" :disabled="busy" @click="refresh">返回设置</actionButton>
          <actionButton v-if="page.offset > 0" size="medium" :disabled="busy"
            @click="showConflicts(page.offset - page.pageSize)">上一页</actionButton>
          <actionButton v-if="page.offset + page.items.length < status.conflicts" size="medium" :disabled="busy"
            @click="showConflicts(page.offset + page.pageSize)">下一页</actionButton>
        </template>
        <template v-else-if="preview">
          <actionButton size="medium" variant="secondary" :disabled="busy" @click="back">返回修改</actionButton>
          <actionButton size="medium" :disabled="busy" @click="review">重新预览</actionButton>
          <actionButton size="medium" variant="ink" :disabled="busy" @click="save(preview.settings, preview.token)">
            {{ switching ? "确认切换并同步" : "确认并同步" }}
          </actionButton>
        </template>
        <template v-else>
          <actionButton size="medium" :disabled="busy" @click="refresh">刷新状态</actionButton>
          <actionButton v-if="action === 'stop' || action === 'reduce'" size="medium" variant="secondary" :disabled="busy" @click="revoke">
            {{ action === "stop" ? "关闭云同步" : "缩小同步范围" }}
          </actionButton>
          <actionButton v-else-if="action === 'preview'" size="medium" variant="ink" :disabled="busy" @click="review">
            预览同步范围
          </actionButton>
          <actionButton v-else-if="action === 'sync'" size="medium" variant="ink" :disabled="busy" @click="sync">立即同步</actionButton>
        </template>
      </div>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId } from "vue";
import axios from "axios";
import type { LifeCloudConflict, LifeCloudScope, LifeCloudSettings, LifeCloudStatus, LifeCommand } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import checkBox from "@coda/ui/checkBox";
import inlineAlert from "@coda/ui/inlineAlert";
import modalDialog from "@coda/ui/modalDialog";
import segmentedRadio from "@coda/ui/segmentedRadio";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { isMacWindow } from "@/lib/platform";
import { lifeRequest, momentLabel } from "./records";

const emit = defineEmits<{ close: []; changed: [] }>();
const id = useId();
const categories = [
  { key: "preferences", label: "生活记忆", description: "固定偏好、商户别名、分类习惯和转账用途规则。学习计数和临时推断留在本机。" },
  { key: "wallets", label: "钱包配置", description: "账户、分类、子钱包、历史范围和筛选规则，可能含对方名称。单笔手动归属需同时开启完整账单。" },
  { key: "entries", label: "完整账单", description: "主账流水、金额、时间、账户、分类、标签、备注、转账与退款关联、修订及删除状态。原件另行授权。" },
  { key: "attachments", label: "原始截图与附件", description: "原件和整页识别文本可能含完整交易信息。单独同步附件时等待原账关联。" },
] as const;
const off: LifeCloudSettings = { provider: "off", preferences: false, wallets: false, entries: false, attachments: false };
const status = ref<LifeCloudStatus>();
const page = computed(() => status.value?.conflictPage);
type Choice = "local" | "remote";
const decision = ref<{ row: LifeCloudConflict; choice: Choice; label: string; effect: string }>();
const draft = ref({ ...off });
const preview = ref<{
  settings: LifeCloudSettings;
  status: LifeCloudStatus;
  token: string;
  rows: (LifeCloudScope & { label: string; description: string })[];
}>();
const shown = computed(() => preview.value?.status ?? status.value);
const title = computed(() => {
  if (preview.value) return "确认同步范围";
  if (decision.value) return "确认" + decision.value.label;
  return page.value ? "同步冲突" : "生活云同步";
});
const summary = ref<HTMLElement>();
const progress = ref("");
const failure = ref("");
const notice = ref("");
const busy = computed(() => !!progress.value);
const icloudVisible = computed(() => isMacWindow && !!status.value?.icloudVisible);
const unavailable = computed(() => draft.value.provider === "icloud" && (!icloudVisible.value || !status.value?.icloudAvailable));
const needsLogin = computed(() => draft.value.provider === "coda" && status.value?.settings.provider !== "icloud" && !status.value?.account?.trim());
const providers = computed(() => [
  { value: "off", label: "关闭" },
  { value: "coda", label: "Coda 云账户" },
  ...(icloudVisible.value ? [{ value: "icloud", label: "iCloud", disabled: !status.value?.icloudAvailable }] : []),
]);
const selected = computed(() => categories.filter(item => draft.value[item.key]));
const switching = computed(() => status.value?.settings.provider !== "off" && draft.value.provider !== status.value?.settings.provider);
const previewHint = computed(() => status.value?.settings.provider === "off"
  ? "预览有效期为 5 分钟，过期后请重新预览。"
  : "每次预览最多暂停原渠道同步 5 分钟。到期未确认且原授权仍有效时，原渠道会自动恢复同步。过期后请重新预览。");
const removed = computed(() => categories.filter(item => status.value?.settings[item.key] && !draft.value[item.key]).map(item => item.label));
const action = computed(() => {
  const current = status.value?.settings;
  if (!current) return;
  const same = current.provider === draft.value.provider;
  if (current.provider !== "off" && (draft.value.provider === "off" || (same && !selected.value.length))) return "stop";
  if (draft.value.provider === "off" || !selected.value.length) return;
  const expanding = !same || selected.value.some(item => !current[item.key]);
  if (!expanding && removed.value.length) return "reduce";
  if (unavailable.value || needsLogin.value) return;
  if (expanding) return "preview";
  if (status.value?.account?.trim()) return "sync";
});

function providerName(provider: string) {
  return providers.value.find(item => item.value === provider)?.label ?? "原渠道";
}
function sizeLabel(bytes: number) {
  if (bytes < 1024) return bytes + " B";
  const megabytes = bytes >= 1024 * 1024;
  return (bytes / (megabytes ? 1024 * 1024 : 1024)).toFixed(1) + (megabytes ? " MiB" : " KiB");
}
function back() {
  preview.value = undefined;
  void nextTick(() => summary.value?.focus());
}
function clearFeedback() {
  failure.value = "";
  notice.value = "";
}
function close(done: () => void) {
  if (!writing) done();
}
function refresh() {
  void run({ action: "cloudStatus" }, "正在读取同步状态");
}
function showConflicts(offset: number) {
  void run({ action: "cloudStatus", offset }, "正在读取同步冲突");
}
function conflictLabel(row: LifeCloudConflict) {
  const category = categories.find(item => item.key === row.scope);
  return (category?.label ?? row.scope) + " · " + row.reference;
}
function choose(row: LifeCloudConflict, choice: Choice) {
  clearFeedback();
  const local = choice === "local";
  const label = local ? "保留本机" : "采用云端";
  const target = local ? "云端" : "本机";
  let effect = row[choice].deleted ? "将删除" + target + "的这一项。" : "将覆盖" + target + "的版本。";
  if (!local && row.scope === "wallets" && row.remote.deleted && !row.local.deleted) {
    effect = "将删除本机的这项钱包配置。若该项是子钱包，还会清除其历史规则、自动匹配结果、手动关联（加入或排除）及相关撤销记录。主账原始账单会保留。";
  }
  decision.value = { row, choice, label, effect };
  void nextTick(() => summary.value?.focus());
}
function cancelChoice() {
  decision.value = undefined;
  void nextTick(() => summary.value?.focus());
}
function resolve() {
  if (!page.value || !decision.value) return;
  const { row, choice } = decision.value;
  void run({
    action: "cloudResolve", requestId: crypto.randomUUID(), offset: page.value.offset,
    cloudToken: row.token, cloudChoice: choice,
  }, "正在核对两端版本");
}
function review() {
  void run({ action: "cloudPreview", requestId: crypto.randomUUID(), cloudSettings: { ...draft.value } }, "正在核对同步范围");
}
function save(cloudSettings: LifeCloudSettings, cloudToken?: string) {
  void run({ action: "cloudSave", requestId: crypto.randomUUID(), cloudSettings, cloudToken }, "正在保存同步设置");
}
function sync() {
  void run({ action: "cloudSync", requestId: crypto.randomUUID() }, "正在同步");
}
async function revoke() {
  const stopping = action.value === "stop";
  const settings = stopping ? off : { ...draft.value };
  const title = stopping ? "关闭云同步" : "缩小同步范围";
  const scope = stopping ? "所有类别" : removed.value.join("、");
  const account = status.value?.account;
  const target = account ? "账户 · " + account + "\n" : "";
  try {
    await confirmDialog.confirm(target + "停止收发" + scope + "并清除对应待发任务。本机和云端已有的副本都会保留。", title, {
      confirmButtonText: "确认" + title, cancelButtonText: "取消",
    });
  } catch { return; }
  if (!closed) save(settings);
}

let closed = false;
let writing = false;
async function run(command: LifeCommand, message: string) {
  if (busy.value || closed) return;
  writing = command.action === "cloudSave" || command.action === "cloudSync" || command.action === "cloudResolve";
  progress.value = message;
  clearFeedback();
  try {
    const { cloudStatus, cloudToken } = await lifeRequest(command);
    if (closed) return;
    if (!cloudStatus) throw new Error("未取得云同步状态，请刷新后核对。");
    if (command.action === "cloudPreview" && command.cloudSettings) {
      const settings = command.cloudSettings;
      if (!cloudStatus.account?.trim() || !cloudToken || settings.provider !== cloudStatus.settings.provider ||
          categories.some(item => settings[item.key] !== cloudStatus.settings[item.key]) ||
          (settings.provider === "icloud" && (!cloudStatus.icloudVisible || !cloudStatus.icloudAvailable))) {
        throw new Error(cloudStatus.warning || "未能核实目标账户和同步范围，请刷新后重新预览。");
      }
      const rows = categories.filter(item => settings[item.key]).map(({ key, label, description }) => {
        const row = cloudStatus.scopes.find(item => item.scope === key);
        if (!row) throw new Error("缺少" + label + "的预览，请刷新后重新预览。");
        return { ...row, label, description };
      });
      preview.value = { settings, status: cloudStatus, token: cloudToken, rows };
      void nextTick(() => summary.value?.focus());
      return;
    }
    status.value = cloudStatus;
    draft.value = { ...cloudStatus.settings };
    preview.value = undefined;
    decision.value = undefined;
    if (command.offset !== undefined) void nextTick(() => summary.value?.focus());
    if (command.action === "cloudResolve") notice.value = "已处理这项冲突";
    if (!cloudStatus.warning && command.action === "cloudSave") notice.value = "同步设置已保存";
    if (!cloudStatus.warning && !cloudStatus.conflicts && command.action === "cloudSync") notice.value = "同步完成";
  } catch (error) {
    preview.value = undefined;
    decision.value = undefined;
    if (command.action !== "cloudPreview") status.value = undefined;
    failure.value = axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || error.message
      : error instanceof Error ? error.message : "云同步操作失败";
  } finally {
    progress.value = "";
    if (!closed && writing) emit("changed");
    writing = false;
  }
}

const accountEvents = ["coda:account-scope-changed", "coda:account-invalidated", "coda:account-replaced", "coda:account-authenticated"];
function dismiss() {
  closed = true;
  decision.value = undefined;
  preview.value = undefined;
  status.value = undefined;
  emit("close");
}
onMounted(() => {
  for (const event of accountEvents) window.addEventListener(event, dismiss);
  refresh();
});
onBeforeUnmount(() => {
  closed = true;
  for (const event of accountEvents) window.removeEventListener(event, dismiss);
});
</script>

<style scoped lang="scss">
.lifeCloud {
  display: grid;
  gap: var(--uiSpace12);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  .summary, .scope {
    display: grid;
    gap: var(--uiSpace4);
    font-variant-numeric: tabular-nums;
  }
  .summary {
    background: var(--uiFillSubtle);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusControl);
    &:focus { outline: none; background: var(--uiFocusPlate); }
  }
  .scope {
    padding-block: var(--uiSpace8);
    .choices {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      margin-block-start: var(--uiSpace4);
    }
    & + .scope { border-block-start: 1px solid var(--uiBorderSubtle); }
  }
  p { margin: 0; color: var(--uiTextSecondary); }
}
</style>
