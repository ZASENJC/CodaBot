<template>
  <section ref="rootRef" class="kernelPanel" tabindex="-1" data-quote-skip="1" :aria-label="command.title" @keydown.esc.stop="emit('close')">
    <header class="panelHead">
      <actionButton v-if="output" iconOnly aria-label="返回列表" title="返回" @click="output = undefined">
        <icon-arrow-left :size="16" aria-hidden="true" />
      </actionButton>
      <component :is="command.icon" v-else class="panelIcon" :size="16" aria-hidden="true" />
      <strong class="panelTitle" :title="output?.title">{{ output?.title ?? command.title }}</strong>
      <template v-if="!output">
        <textInput v-if="searchable" v-model="filter" class="panelSearch" type="search" size="small" placeholder="搜索" :aria-label="`搜索${command.title}`" />
        <actionButton v-if="page === 'archive' && session?.messages.length" :loading="acting === 'archive'" :disabled="busy" @click="archiveCurrent">归档当前对话</actionButton>
      </template>
      <actionButton v-if="readAction()" iconOnly aria-label="刷新" title="刷新" :loading="loading" @click="refresh">
        <icon-refresh :size="16" aria-hidden="true" />
      </actionButton>
      <actionButton iconOnly aria-label="收起" title="收起" @click="emit('close')">
        <icon-x :size="16" aria-hidden="true" />
      </actionButton>
    </header>

    <div v-if="error" class="panelError" role="alert">
      {{ error }}
      <actionButton v-if="store.reportIssue" size="small" @click="store.reportIssue('action', page, failureCode)">反馈兼容问题</actionButton>
    </div>

    <form v-if="page === 'review'" class="panelForm" @submit.prevent="startReview">
      <div class="scopeList" role="radiogroup" aria-label="审查范围">
        <button
          v-for="item in reviewScopes"
          :key="item.type"
          type="button"
          role="radio"
          class="scopeItem"
          :aria-checked="scope.type === item.type"
          @click="pickScope(item)">
          {{ item.label }}
        </button>
      </div>
      <div class="formLine">
        <textInput v-if="scope.hint" v-model="scopeText" size="small" :placeholder="scope.hint" :aria-label="scope.hint" />
        <actionButton nativeType="submit" variant="ink" size="small" :loading="acting === 'submit'" :disabled="busy || Boolean(scope.hint && !scopeText.trim())">开始审查</actionButton>
      </div>
    </form>

    <form v-else-if="page === 'goal'" class="panelForm" @submit.prevent="startGoal">
      <div v-if="goal" class="goalNow">
        <span class="rowBadge" :data-tone="goalTone">{{ goalLabels[goal.status] }}</span>
        <span class="goalMeta">{{ goalProgress(goal) }}</span>
        <actionButton v-if="goal.status === 'active'" iconOnly aria-label="暂停目标" title="暂停" :loading="acting === 'state'" @click="run('state', { action: 'changeGoal', status: 'paused' })">
          <icon-player-pause :size="16" aria-hidden="true" />
        </actionButton>
        <actionButton v-else-if="goal.status !== 'complete'" iconOnly aria-label="继续目标" title="继续" :loading="acting === 'state'" :disabled="mustWait" @click="run('state', { action: 'changeGoal', status: 'active' })">
          <icon-player-play :size="16" aria-hidden="true" />
        </actionButton>
        <actionButton v-if="countsTokens && goal.status !== 'complete'" iconOnly aria-label="标为完成" title="标为完成" :loading="acting === 'complete'" @click="run('complete', { action: 'changeGoal', status: 'complete' })">
          <icon-check :size="16" aria-hidden="true" />
        </actionButton>
        <actionButton iconOnly aria-label="清除目标" title="清除" :loading="acting === 'clear'" @click="clearGoal">
          <icon-trash :size="16" aria-hidden="true" />
        </actionButton>
      </div>
      <p v-if="goal?.reason" class="panelNote">{{ goal.reason }}</p>
      <textInput v-model="objective" type="textarea" :rows="3" resize="none" maxlength="4000" placeholder="做到什么程度算完成" aria-label="目标" />
      <div class="formLine">
        <label class="limitField">
          <span>{{ countsTokens ? "Token 上限" : "轮数上限" }}</span>
          <textInput v-model="limit" size="small" inputmode="numeric" :placeholder="countsTokens ? '不限' : '默认'" />
        </label>
        <actionButton nativeType="submit" variant="ink" size="small" title="会自己接着跑多轮，直到完成、暂停或到达上限" :loading="acting === 'submit'" :disabled="mustWait || !objective.trim()">
          {{ goal && goal.status !== "complete" ? "更新" : "开始" }}
        </actionButton>
      </div>
    </form>

    <form v-else-if="page === 'rename'" class="panelForm formLine" @submit.prevent="rename">
      <textInput v-model="name" size="small" maxlength="200" aria-label="会话名称" />
      <actionButton nativeType="submit" variant="ink" size="small" :loading="acting === 'submit'" :disabled="!name.trim()">保存</actionButton>
    </form>

    <pre v-else-if="output" class="panelOutput" tabindex="0" aria-label="任务输出">{{ output.text || "(无输出)" }}</pre>

    <div v-else class="panelRows">
      <p v-if="result.legacy" class="panelNote">旧格式的会话不能回退，可以分出新对话。</p>
      <div v-for="(row, index) in rows" :key="row.id ?? `${index}:${row.name}`" class="rowItem">
        <component
          :is="rowClick(row) ? 'button' : 'div'"
          class="rowMain"
          :type="rowClick(row) ? 'button' : undefined"
          :title="[row.name, row.detail].filter(Boolean).join('\n')"
          @click="rowClick(row)?.()">
          <span class="rowName">{{ row.name }}</span>
          <span v-if="row.detail" class="rowDetail" :class="{ full: row.tone === 'danger' }">{{ row.detail }}</span>
        </component>
        <span v-if="row.badge" class="rowBadge" :data-tone="row.tone">{{ row.badge }}</span>
        <time v-if="row.at" class="rowTime" :title="formatHarnessMessageTime(row.at)?.full">{{ formatHarnessMessageTime(row.at)?.short }}</time>
        <actionButton
          v-for="button in row.buttons?.filter(item => item.action.action !== 'branch' || can('branch'))"
          :key="button.label"
          :iconOnly="Boolean(buttonIcons[button.action.action])"
          :aria-label="button.label"
          :title="button.label"
          :loading="acting === `${row.id ?? index}:${button.label}`"
          @click="press(row, `${row.id ?? index}:${button.label}`, button)">
          <component :is="buttonIcons[button.action.action]" v-if="buttonIcons[button.action.action]" :size="16" aria-hidden="true" />
          <template v-else>{{ button.label }}</template>
        </actionButton>
      </div>
      <p v-if="!rows.length && !loading && !error" class="panelNote">没有内容</p>
      <actionButton v-if="result.nextCursor" class="moreButton" :disabled="loading" @click="load(result.nextCursor)">载入更多</actionButton>
    </div>

    <form v-if="page === 'plugins' && can('addMarketplace')" class="panelForm formLine" @submit.prevent="addMarketplace">
      <textInput v-model="source" size="small" placeholder="添加插件市场：GitHub 仓库、网址或本机目录" aria-label="插件市场来源" />
      <actionButton nativeType="submit" iconOnly variant="secondary" size="small" aria-label="添加插件市场" title="添加" :loading="acting === 'submit'" :disabled="!source.trim()">
        <icon-plus :size="16" aria-hidden="true" />
      </actionButton>
    </form>
  </section>
</template>

<script setup lang="ts">
// 本机 `dsh` / `codex` 的操作面板，停在输入框上方：审查、目标与改名是小表单，其余都是内核给的列表，
// 行、角标、按钮与确认的话照后端返回的显示。每次打开重新建立，`page` 与 `sessionId` 不会中途变化。
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch, type Component } from "vue";
import {
  IconArrowBackUp, IconArrowLeft, IconCheck, IconGitFork, IconPlayerPause, IconPlayerPlay, IconPlayerStopFilled, IconPlus, IconRefresh, IconRestore, IconTerminal2, IconTrash, IconX,
} from "@tabler/icons-vue";
import type { KernelAction, KernelActionName, KernelActionResult, KernelButton, KernelItem, KernelReviewTarget } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { formatHarnessMessageTime } from "../rows/toolMeta";
import type { AcpSessionStore } from "./acpSession";
import { goalLabels, goalProgress, kernelCommandOf, type KernelPage } from "./kernelCommands";

const props = defineProps<{
  store: AcpSessionStore;
  sessionId: string;
  page: KernelPage;
  /** 命令后面带的文字。 */
  seed?: string;
}>();
const emit = defineEmits<{ close: []; useSkill: [text: string] }>();

const { remote, toast, confirmDialog, components: { actionButton, textInput } } = useHost();

const buttonIcons: Partial<Record<KernelActionName, Component>> = {
  branch: IconGitFork,
  revert: IconArrowBackUp,
  restore: IconRestore,
  remove: IconTrash,
  jobOutput: IconTerminal2,
  stopJob: IconPlayerStopFilled,
  removePlugin: IconTrash,
  updateMarketplace: IconRefresh,
  removeMarketplace: IconTrash,
};

const command = kernelCommandOf(props.page);
const session = computed(() => props.store.openSessions[props.sessionId]);
const directory = session.value?.directory ?? "";
const busy = computed(() => Boolean(session.value?.running));
const goal = computed(() => session.value?.goal);
/** `codex` 的目标按 token 限量、能手动标完成，开始前要等回合结束；`dsh` 按轮数，随时能改。 */
const countsTokens = props.store.vendor === "codex";
const mustWait = computed(() => countsTokens && busy.value);
const can = (name: KernelActionName) => props.store.features.value.actions.includes(name);

const result = shallowRef<KernelActionResult>({});
const loading = ref(false);
/** 正在执行的那个按钮。 */
const acting = ref("");
const error = ref("");
const failureCode = ref<string>();
function setFailure(reason: unknown) {
  failureCode.value = (reason as { code?: string } | null)?.code;
  error.value = reasonOf(reason);
}
const output = ref<{ title: string; text: string }>();

// —— 列表 ——

/** 历史与归档由内核按标题搜索，其余列表在本地筛选。 */
const remoteSearch = props.page === "resume" || props.page === "archive";
const filter = ref((remoteSearch && props.seed) || "");
const searchable = computed(() => remoteSearch || (result.value.items?.length ?? 0) > 8);
const rows = computed(() => {
  const items = result.value.items ?? [];
  const wanted = filter.value.trim().toLowerCase();
  return remoteSearch || !wanted ? items : items.filter(item => `${item.name} ${item.detail ?? ""}`.toLowerCase().includes(wanted));
});

function readAction(cursor?: string): KernelAction | undefined {
  const query = filter.value.trim() || undefined;
  switch (props.page) {
    case "resume": return { action: "threads", list: "history", query, cursor };
    case "archive": return { action: "threads", list: "archived", query, cursor };
    case "jobs":
    case "mcp": return { action: props.page, cursor };
    case "goal":
    case "turns":
    case "skills":
    case "plugins":
    case "hooks": return { action: props.page };
  }
}

const reasonOf = (reason: unknown) => (reason instanceof Error && reason.message ? reason.message : "没有成功，请重试");

let serial = 0;
async function load(cursor?: string) {
  const action = readAction(cursor);
  if (!action) return;
  const mine = ++serial;
  loading.value = true;
  error.value = "";
  try {
    const found = await props.store.kernelAction(props.sessionId, action);
    if (mine === serial) result.value = cursor ? { ...found, items: [...(result.value.items ?? []), ...(found.items ?? [])] } : found;
  } catch (reason) {
    if (mine === serial) setFailure(reason);
  } finally {
    if (mine === serial) loading.value = false;
  }
}

function refresh() {
  if (props.page === "mcp" && can("reloadMcp")) void run("refresh", { action: "reloadMcp" });
  else void load();
}

let searchTimer: ReturnType<typeof setTimeout> | undefined;
watch(filter, () => {
  if (!remoteSearch) return;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => void load(), 300);
});
// 任务有变化、回合开始或结束后，列表跟着更新。
watch(
  () => (props.page === "jobs" ? session.value?.tasks?.map(task => `${task.id}:${task.status}`).join() : props.page === "turns" && busy.value),
  () => void load(),
);
// 去浏览器登录 MCP 服务，回来时看一眼结果。
let signingIn = false;
function onFocus() {
  if (!signingIn) return;
  signingIn = false;
  void load();
}

/** 点行本身：历史打开那段对话，技能填进输入框；没有可做的为空。 */
function rowClick(row: KernelItem): (() => void) | undefined {
  const { open } = row;
  if (open) {
    return () => {
      emit("close");
      void props.store.openSession(directory, open, { force: true });
    };
  }
  if (props.page !== "skills") return undefined;
  if (row.name.startsWith("/")) return () => emit("useSkill", row.name);
  return row.tone === "active" ? () => emit("useSkill", `$${row.name}`) : undefined;
}

// —— 执行 ——

const ask = (message: string, label: string, danger = true) => confirmDialog
  .confirm(message, label, { type: danger ? "warning" : "info", confirmButtonText: label, cancelButtonText: "取消" })
  .then(Boolean, () => false);

/** 执行一项操作；成功返回结果，列表随后按它更新。 */
async function run(key: string, action: KernelAction): Promise<KernelActionResult | undefined> {
  if (acting.value) return undefined;
  acting.value = key;
  error.value = "";
  try {
    const done = await props.store.kernelAction(props.sessionId, action);
    if (done.note) toast.success(done.note);
    if (done.authUrl) {
      signingIn = true;
      await remote.openExternal(done.authUrl);
    }
    await settle(action, done);
    return done;
  } catch (reason) {
    setFailure(reason);
    return undefined;
  } finally {
    acting.value = "";
  }
}

async function settle(action: KernelAction, done: KernelActionResult) {
  switch (action.action) {
    case "jobOutput":
    case "mcpLogin":
      return;
    case "branch":
      if (done.sessionId) await props.store.openBranch(directory, done.sessionId, props.sessionId);
      return emit("close");
    case "revert":
      await props.store.reloadSession(directory, props.sessionId);
      refreshSessions();
      return emit("close");
    case "restore":
      refreshSessions();
      break;
  }
  void load();
}

async function press(row: KernelItem, key: string, button: KernelButton) {
  if (acting.value || (button.confirm && !await ask(button.confirm, button.label, button.danger))) return;
  const done = await run(key, button.action);
  if (done?.output !== undefined) output.value = { title: row.name, text: done.output };
}

function refreshSessions() {
  void props.store.loadDirectorySessions(directory, { force: true });
}

async function archiveCurrent() {
  if (!await ask("归档后从左栏移到这里，随时可以恢复。", "归档当前对话", false)) return;
  acting.value = "archive";
  error.value = "";
  try {
    await props.store.kernelAction(props.sessionId, { action: "archive" });
    const active = props.store.activeSessionId.value === props.sessionId;
    props.store.forgetSession(props.sessionId);
    emit("close");
    refreshSessions();
    if (active) await props.store.createSession(directory);
  } catch (reason) {
    setFailure(reason);
  } finally {
    acting.value = "";
  }
}

const source = ref("");
async function addMarketplace() {
  if (await run("submit", { action: "addMarketplace", source: source.value.trim() })) source.value = "";
}

// —— 审查 ——

type ReviewScope = { type: KernelReviewTarget["type"]; label: string; hint?: string };
const reviewScopes: readonly ReviewScope[] = [
  { type: "uncommittedChanges", label: "未提交的改动" },
  { type: "baseBranch", label: "和分支比", hint: "基准分支，如 main" },
  { type: "commit", label: "某次提交", hint: "提交的 SHA" },
  { type: "custom", label: "自定要求", hint: "想重点看什么" },
];
const scopeText = ref((props.page === "review" && props.seed) || "");
const scope = ref<ReviewScope>(scopeText.value ? reviewScopes[3]! : reviewScopes[0]!);

function pickScope(item: ReviewScope) {
  if (scope.value === item) return;
  scope.value = item;
  scopeText.value = "";
}

function reviewTarget(): KernelReviewTarget {
  const text = scopeText.value.trim();
  switch (scope.value.type) {
    case "baseBranch": return { type: "baseBranch", branch: text };
    case "commit": return { type: "commit", sha: text };
    case "custom": return { type: "custom", instructions: text };
    default: return { type: "uncommittedChanges" };
  }
}

async function startReview() {
  if (await run("submit", { action: "review", target: reviewTarget() })) emit("close");
}

// —— 目标 ——

const objective = ref((props.page === "goal" && props.seed) || goal.value?.objective || "");
const limit = ref(String(goal.value?.tokenBudget ?? goal.value?.maxRounds ?? ""));
const goalTone = computed(() => {
  const status = goal.value?.status;
  if (status === "active") return "active";
  return status === "paused" || status === "complete" ? undefined : "warning";
});
// 打开时还没取到目标：取到后补上，已经写了字的不覆盖。
watch(goal, found => {
  if (!found || objective.value) return;
  objective.value = found.objective;
  limit.value = String(found.tokenBudget ?? found.maxRounds ?? "");
});

async function startGoal() {
  const budget = limit.value.trim() ? Number(limit.value) : undefined;
  if (budget !== undefined && !(Number.isSafeInteger(budget) && budget > 0)) {
    failureCode.value = undefined;
    error.value = "上限要填正整数";
    return;
  }
  if (await run("submit", { action: "setGoal", objective: objective.value.trim(), budget })) emit("close");
}

async function clearGoal() {
  if (goal.value?.status !== "complete" && !await ask("清除后不再接着跑，已经做完的不受影响。", "清除目标")) return;
  if (!await run("clear", { action: "clearGoal" })) return;
  objective.value = "";
  limit.value = "";
}

// —— 改名 ——

const name = ref((props.page === "rename" && props.seed) || session.value?.title || "");
async function rename() {
  if (!await run("submit", { action: "rename", name: name.value.trim() })) return;
  refreshSessions();
  emit("close");
}

const rootRef = ref<HTMLElement>();
onMounted(() => {
  window.addEventListener("focus", onFocus);
  (rootRef.value?.querySelector<HTMLElement>("input, textarea") ?? rootRef.value)?.focus();
  void load();
});
onBeforeUnmount(() => {
  serial += 1;
  clearTimeout(searchTimer);
  window.removeEventListener("focus", onFocus);
});
</script>

<style lang="scss" scoped>
.kernelPanel {
  position: relative;
  z-index: 3;
  display: flex;
  flex-direction: column;
  flex-shrink: 0;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  width: calc(100% - 48px);
  max-width: 660px;
  max-height: min(45vh, 380px);
  margin: var(--uiSpace8) auto 0;
  padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  // 打开时由程序聚焦，好让 Esc 直接收起。
  &:focus { outline: none; }
}

.panelHead {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  min-height: 32px;

  :deep(.panelSearch) {
    flex: 0 1 200px;
    min-width: 72px;
  }
}

.panelIcon {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.panelTitle {
  flex: 1 1 auto;
  min-width: 0;
  margin-left: var(--uiSpace4);
  overflow: hidden;
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

// 有搜索框时让搜索框变窄，不截页名。
.panelHead:has(.panelSearch) > .panelTitle { flex-shrink: 0; }

.panelError,
.panelNote {
  flex-shrink: 0;
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  overflow-wrap: anywhere;
}

.panelError { color: var(--uiDangerText); }

.panelForm {
  display: flex;
  flex-direction: column;
  flex-shrink: 0;
  gap: var(--uiSpace8);
  min-width: 0;
  margin: 0;
  padding-right: var(--uiSpace4);
}

.formLine {
  display: flex;
  flex-direction: row;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);

  > :deep(.textInput) {
    flex: 1;
    min-width: 0;
  }
}

.scopeList {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace2);
}

.scopeItem {
  height: 28px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); }

  &[aria-checked="true"] {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 500;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.goalNow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
}

.goalMeta {
  flex: 1;
  min-width: 0;
  margin-left: var(--uiSpace4);
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-variant-numeric: tabular-nums;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.limitField {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  margin-right: auto;
  color: var(--uiTextSecondary);
  white-space: nowrap;

  :deep(.textInput) { width: 112px; }
}

.panelRows {
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
}

.rowItem {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  min-height: 36px;
  border-radius: var(--uiRadiusSm);

  &:hover { background: var(--uiFillSubtle); }
}

.rowMain {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  padding: var(--uiSpace4) var(--uiSpace8);
  border: 0;
  border-radius: inherit;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;

  &:is(button) { cursor: pointer; }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.rowName,
.rowDetail {
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rowDetail {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  // 出错的原因要看全。
  &.full {
    white-space: normal;
    overflow-wrap: anywhere;
  }
}

.rowBadge {
  flex-shrink: 0;
  padding: 0 var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: 20px;

  &[data-tone="active"] {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }

  &[data-tone="danger"] {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }

  &[data-tone="warning"] { color: var(--uiWarningText); }
}

.rowTime {
  flex-shrink: 0;
  margin: 0 var(--uiSpace4);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}

.moreButton { align-self: center; }

.panelOutput {
  min-height: 0;
  margin: 0;
  overflow: auto;
  overscroll-behavior: contain;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
