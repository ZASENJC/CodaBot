<template>
  <!-- 状态条上方的提示：每条一块，固定两行、宽度随内容，排满一行再换行；完整说明放在标题与按钮的悬停提示里。
       需要处理才能继续的（出错、暂停）排在前面；关闭类操作（不再提示、忽略、暂不、关闭、收起）一律是右上角的 ×。 -->
  <div v-if="hasAny" class="syncAlerts">
    <alertBlock v-if="status.state === 'error' || status.error" tone="danger" :icon="IconAlertCircle" title="检查两边时出错" :meta="status.error ?? ''" urgent />

    <alertBlock
      v-if="status.pause?.kind === 'burst' && status.pause.burst"
      tone="warn"
      :icon="IconPlayerPause"
      :title="`联调要带来的改动较多：${burstShort(status.pause.burst)}`"
      :tip="burstTip"
      urgent>
      <template v-if="excluding">
        <input v-model.trim="excludeRule" class="ruleInput" spellcheck="false" placeholder="如 dist/" aria-label="排除规则" title="排除规则，如 dist/" @keydown.enter="excludeRule && exclude()" />
        <button type="button" class="chip primary" :disabled="Boolean(busy) || !excludeRule" @click="exclude">排除</button>
        <button type="button" class="chip" @click="excluding = false">取消</button>
      </template>
      <template v-else>
        <button type="button" class="chip primary" :disabled="Boolean(busy)" @click="resolve('continue')">{{ busy === "continue" ? "传输中…" : "照常带来" }}</button>
        <button type="button" class="chip" :disabled="Boolean(busy)" title="把这批改动所在目录加入排除规则，再带来其余改动" @click="startExclude">排除…</button>
        <button type="button" class="chip danger" :disabled="Boolean(busy)" :title="undoTip" @click="resolve('undo')">跳过这批</button>
      </template>
    </alertBlock>

    <alertBlock v-else-if="status.pause && status.pause.kind !== 'user'" tone="warn" :icon="IconPlayerPause" :title="status.pause.kind === 'lock' ? '本机目录不可用' : '有文件名冲突'" :meta="status.pause.message">
      <button v-if="status.pause.kind === 'attention'" type="button" class="chip" @click="store.openDetail(id, status.counts.conflicts ? 'conflict' : 'review')">查看</button>
      <button v-else type="button" class="chip primary" :disabled="Boolean(busy)" @click="resume">恢复</button>
    </alertBlock>

    <alertBlock
      v-if="build"
      :tone="build.phase === 'failed' ? 'danger' : 'info'"
      :icon="IconHammer"
      :title="buildTitles[build.phase]"
      :meta="build.message"
      :closeLabel="build.phase === 'syncing' || build.phase === 'sending' ? '' : '关闭'"
      @close="store.setRecord(store.buildProgress, id, undefined)" />

    <!-- 提交已传到、但接收一端的文件没更新：说明原因，需要确认的给出继续的办法 -->
    <alertBlock
      v-if="handoffResult"
      tone="warn"
      :icon="IconArrowsExchange"
      title="提交已取到，文件还没更新"
      :meta="handoffResult.message"
      :tip="handoffResult.message"
      closeLabel="收起"
      @close="store.toggleSync(status)">
      <button v-if="handoffResult.needs" type="button" class="chip primary" :disabled="Boolean(busy)" @click="syncIn(handoffResult.needs)">{{ allowTexts[handoffResult.needs] }}</button>
    </alertBlock>

    <!-- 正在看的终端不在当前工程同步的工作树里：说清两边各在哪，给出跟过去的办法。文案写工程名，不用「本工程」「左侧」 -->
    <alertBlock
      v-if="away"
      :icon="IconTerminal2"
      :title="`终端在 ${away.label}`"
      :tip="awayTip"
      :meta="`${projectName} 在 ${syncedName}`"
      closeLabel="不再提示"
      @close="dismissAway">
      <button v-if="away.own" type="button" class="chip primary" :title="`切到工程 ${away.own.binding.localDirectory}`" @click="enterOwn">切到 {{ baseName(away.own.binding.localDirectory) }}</button>
      <template v-else>
        <button v-if="!away.worktree.main" type="button" class="chip primary" :title="`在本机另建同一分支的文件夹，与 ${projectName} 互不影响`" @click="store.pickWorktree(id, away.worktree.path, 'project')">开成新工程…</button>
        <button type="button" class="chip" :title="`让 ${projectName} 换到 ${away.label}（会换掉 ${projectName} 的本机文件，先确认）`" @click="store.pickWorktree(id, away.worktree.path, 'switch')">换到它…</button>
      </template>
    </alertBlock>

    <alertBlock
      v-if="newWorktrees.length"
      :icon="IconGitBranch"
      :title="newWorktrees.length === 1 ? `新工作树 ${worktreeName(newWorktrees[0]!)}` : `${newWorktrees.length} 个新工作树`"
      :tip="newWorktreesTip"
      :meta="newWorktrees.length === 1 ? '' : newWorktrees.map(worktreeName).join('、')"
      closeLabel="忽略这些新工作树"
      @close="!worktreeBusy && dismiss(id, newWorktrees.map(item => item.path))">
      <template v-if="newWorktrees.length === 1">
        <button type="button" class="chip primary" :title="`在本机另建同一分支的文件夹，与 ${projectName} 互不影响`" @click="store.pickWorktree(id, newWorktrees[0]!.path, 'project')">开成新工程…</button>
        <button type="button" class="chip" :title="`让 ${projectName} 换到它（会换掉 ${projectName} 的本机文件，先确认）`" @click="store.pickWorktree(id, newWorktrees[0]!.path, 'switch')">换到它…</button>
      </template>
      <button v-else type="button" class="chip primary" @click="store.pickWorktree(id)">选择…</button>
    </alertBlock>

    <!-- 「同步」：两边提交不同时自动出现，也可点状态栏的「同步」开合；只传提交，点了才传 -->
    <alertBlock
      v-if="store.syncOpen(status) && !handoffResult"
      :icon="canPull ? IconCloudDownload : canPush ? IconCloudUpload : IconGitCommit"
      :title="syncTitle"
      :tip="syncTip"
      :meta="syncMeta"
      closeLabel="收起"
      @close="store.toggleSync(status)">
      <button v-if="stopped" type="button" class="chip primary" :disabled="Boolean(busy)" @click="resume">恢复同步</button>
      <button v-if="canPull" type="button" class="chip primary" :disabled="Boolean(busy)" :title="pullTip" @click="syncIn()">{{ busy === "syncIn" ? "同步中…" : pullText }}</button>
      <button v-if="canPush" type="button" class="chip primary" :disabled="Boolean(busy)" title="先列出要推送的提交，确认后才推" @click="pushOut">{{ busy === "push" ? "推送中…" : "推到远端…" }}</button>
    </alertBlock>
  </div>
</template>

<script setup lang="ts">
import { computed, h, ref } from "vue";
import { IconAlertCircle, IconArrowsExchange, IconCloudDownload, IconCloudUpload, IconGitBranch, IconGitCommit, IconHammer, IconPlayerPause, IconTerminal2 } from "@tabler/icons-vue";
import type { HarnessSyncAllow, HarnessSyncBurst, HarnessSyncPauseAction, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import alertBlock from "./alertBlock.vue";
import { getOutgoing, handoff, resolvePause, resumeBinding } from "./syncApi";
import { useSyncAction } from "./syncActions";
import { useRemoteSession } from "../remoteSession";
import { useTerminalTrees } from "../terminalTree";
import { baseName, formatBytes, headText, headsKey, pathWithin, samePath, syncDiffers, userStopped, worktreeName } from "./syncFormat";
import { useSyncStore } from "./syncStore";
import { useWorktreeProject } from "./worktreeProject";
import { useWorktreeSwitch } from "./worktreeSwitch";

const props = defineProps<{ status: HarnessSyncStatus }>();
const { toast, confirmDialog } = useHost();
const store = useSyncStore();
const { busy, run } = useSyncAction();
const { busy: worktreeBusy, dismiss } = useWorktreeSwitch();
const { enter } = useWorktreeProject();
const session = useRemoteSession();
const trees = useTerminalTrees();

const id = computed(() => props.status.binding.bindingId);
const build = computed(() => store.buildProgress.value[id.value]);
const handoffResult = computed(() => store.handoffNote(props.status));
const excluding = ref(false);
const excludeRule = ref("");
// 已在别的工程中打开的工作树不再提示
const newWorktrees = computed(() => props.status.worktrees.filter(item => item.isNew && !item.prunable && !store.boundAt(props.status.binding.hostId, item.path)));

// 当前工程的名字：本机一侧就是工程本身（或其子目录）时用工程目录名，否则用本机文件夹名。
const projectName = computed(() => {
  const workspace = store.workspaceDirectory.value;
  return baseName(workspace && pathWithin(props.status.binding.localDirectory, workspace) ? workspace : props.status.binding.localDirectory);
});
const syncedName = computed(() => {
  const current = props.status.worktrees.find(item => item.current);
  return current ? worktreeName(current) : props.status.remoteHead?.branch ?? baseName(props.status.binding.remotePath);
});

// 正在看的终端所在的工作树与本工程的不同（只看同一仓库里列得出的工作树；在家目录等别处的不提示）。
// 「不再提示」按终端与工作树记，终端换到别的工作树时重新提示。
const dismissedAway = ref(new Set<string>());
const away = computed(() => {
  const terminal = session.activeTerminal.value;
  if (!terminal || terminal.hostId !== props.status.binding.hostId) return undefined;
  const tree = trees.treeOf(terminal);
  const worktree = tree?.worktree;
  if (!tree || !worktree || trees.inSynced(tree, props.status) || !props.status.worktrees.some(item => samePath(item.path, worktree.path))) return undefined;
  const key = `${terminal.terminalId}|${worktree.path}`;
  if (dismissedAway.value.has(key)) return undefined;
  return { key, label: tree.label, worktree, own: trees.projectOf(props.status.binding.hostId, worktree, props.status) };
});

const awayTip = computed(() => {
  const item = away.value;
  if (!item) return "";
  const own = item.own ? `（工程 ${baseName(item.own.binding.localDirectory)}）` : "";
  const current = store.workspaceDirectory.value && pathWithin(props.status.binding.localDirectory, store.workspaceDirectory.value);
  return `这个终端在 ${item.label}${own}，${current ? "当前工程" : "工程"} ${projectName.value} 在 ${syncedName.value}`;
});

const newWorktreesTip = computed(() => `远端新建了工作树 ${newWorktrees.value.map(worktreeName).join("、")}：可以开成新工程（本机建同一分支的文件夹，会话各归各的），或让 ${projectName.value} 换到它`);

function dismissAway() {
  if (away.value) dismissedAway.value = new Set([...dismissedAway.value, away.value.key]);
}

async function enterOwn() {
  const own = away.value?.own;
  if (own) await enter(own.binding.localDirectory, own.binding.hostId);
}

// 提醒卡随时能打开：没有差异时说明两边一致，停止时给出恢复
const differs = computed(() => syncDiffers(props.status));
const stopped = computed(() => userStopped(props.status));
const canPush = computed(() => differs.value && props.status.git.relation === "ahead");
const canPull = computed(() => differs.value && !canPush.value);

const allowTexts: Record<HarnessSyncAllow, string> = { switchBranch: "切到远端的分支", useRemoteHistory: "改用远端历史" };
const pullText = computed(() => ({ otherBranch: "切到远端的分支…", rewritten: "改用远端历史…", diverged: "取入远端提交" } as Partial<Record<string, string>>)[props.status.git.relation] ?? "同步到本机");
const syncTitle = computed(() => {
  const { relation, ahead, behind, problem } = props.status.git;
  if (stopped.value) return "同步已停止";
  if (problem) return "有一端没有 Git，不能同步";
  if (relation === "same") return "两边提交一致";
  if (relation === "otherBranch") return "两边不在同一分支";
  if (relation === "rewritten") return "远端改写过提交历史";
  if (relation === "diverged") return `两边都有新提交（远端 ${behind}，本机 ${ahead}）`;
  if (relation === "unknown") return "还没查到两边的提交";
  return relation === "ahead" ? `本机有 ${ahead} 个新提交` : `远端有 ${behind} 个新提交`;
});
// 没提交的改动最容易让人以为「没同步上」，有就写在明面上
const uncommitted = computed(() => {
  const { localChanges, remoteChanges } = props.status.git;
  return [remoteChanges ? `远端 ${remoteChanges}` : "", localChanges ? `本机 ${localChanges}` : ""].filter(Boolean).join(" · ");
});
const heads = computed(() => (differs.value ? `本机 ${headText(props.status.localHead)} · 远端 ${headText(props.status.remoteHead)}` : headText(props.status.remoteHead)));
const syncMeta = computed(() => {
  if (stopped.value) return "不再检查，也不提醒";
  if (props.status.git.problem) return "联调仍然可用";
  return uncommitted.value ? `没提交的不会传：${uncommitted.value}` : heads.value;
});
const syncTip = computed(() => {
  const { git } = props.status;
  if (git.problem) return `${git.problem}\n联调不需要 Git：跑命令前会自动带上远端刚改的文件`;
  const lines = [heads.value, "同步只传 Git 提交，点了才传。"];
  if (git.remoteChanges) lines.push(`远端有 ${git.remoteChanges} 处没提交的改动，不会传过来；想直接用上它们，开「联调」`);
  if (git.localChanges) lines.push(`本机有 ${git.localChanges} 处没提交的改动，会保留；会被覆盖时不同步，并列出是哪些文件`);
  return lines.filter(Boolean).join("\n");
});
const pullTip = computed(() => (props.status.git.relation === "diverged" ? "只取入远端提交，不动本机文件；之后由你在本机合并或变基" : "取入远端提交，由 Git 更新本机文件"));

const hasAny = computed(() => {
  const status = props.status;
  const pausedCard = status.pause && status.pause.kind !== "user";
  return Boolean(away.value || status.state === "error" || status.error || pausedCard || newWorktrees.value.length || store.syncOpen(status) || build.value);
});

// 标题只写做了什么、多少个文件；大小、目录与示例放悬停提示
function burstShort(burst: HarnessSyncBurst) {
  return `远端${burst.kind === "add" ? "变更" : "删除"} ${burst.files} 个文件`;
}

const burstTip = computed(() => {
  const pause = props.status.pause;
  const burst = pause?.burst;
  if (!pause || !burst) return "";
  const lines = [pause.message, burstText(burst)];
  if (burst.samples.length) lines.push("", ...burst.samples.slice(0, 5));
  return lines.join("\n");
});

const buildTitles = { syncing: "构建前先同步提交", sending: "正在发送构建", filled: "构建请求已填好", done: "构建已发送", failed: "构建已停止" } as const;

function burstText(burst: HarnessSyncBurst) {
  const action = burst.kind === "add" ? "新增或变更" : "删除";
  return `远端 ${burst.dir ? `${burst.dir} ` : ""}${action} ${burst.files} 个文件（${formatBytes(burst.bytes)}）`;
}

async function resume() {
  const result = await run("resume", () => resumeBinding(id.value), "恢复失败");
  if (!result) return;
  store.apply(result);
  store.setRecord(store.lastHandoff, id.value, undefined);
}

/** 同步到本机；切换分支、改用远端历史先确认。 */
async function syncIn(allow?: HarnessSyncAllow) {
  const { relation } = props.status.git;
  const needed = allow ?? (relation === "otherBranch" ? "switchBranch" : relation === "rewritten" ? "useRemoteHistory" : undefined);
  if (needed) {
    const message = needed === "switchBranch"
      ? `本机仓库会从 ${headText(props.status.localHead)} 切换到 ${headText(props.status.remoteHead)}。未提交的改动会保留；会被覆盖时不切换。`
      : `本机分支会从 ${headText(props.status.localHead)} 改到远端的 ${headText(props.status.remoteHead)}。原来的提交只能从 git reflog 找回；未提交的改动会保留。`;
    const confirmed = await confirmDialog.confirm(message, needed === "switchBranch" ? "切到远端的分支" : "改用远端历史", { confirmButtonText: allowTexts[needed], cancelButtonText: "取消" }).catch(() => null);
    if (!confirmed) return;
  }
  const result = await run("syncIn", () => handoff(id.value, { to: "local", allow: needed }), "同步到本机失败");
  if (!result) return;
  store.setRecord(store.lastHandoff, id.value, result.landed ? undefined : { ...result, key: headsKey(props.status) });
  if (result.landed) toast.success(result.message);
}

/** 推到远端：先列出提交，确认后才推。 */
async function pushOut() {
  const list = await run("push", () => getOutgoing(id.value), "读取要推送的提交失败");
  if (!list) return;
  const shown = list.commits.slice(0, 8).map(item => `${item.commit.slice(0, 7)} ${item.subject}`);
  if (list.count > shown.length) shown.push(`…另有 ${list.count - shown.length} 个提交`);
  const lines = [`推送 ${list.count} 个提交、${list.fileCount} 个文件的改动到 ${props.status.hostAlias}：`, ...shown];
  const confirmed = await confirmDialog.confirm(h("div", { style: "white-space: pre-wrap; overflow-wrap: anywhere" }, lines.join("\n")), "推到远端", { confirmButtonText: "推送", cancelButtonText: "取消" }).catch(() => null);
  if (!confirmed) return;
  const result = await run("push", () => handoff(id.value, { to: "remote" }), "推到远端失败");
  if (!result) return;
  store.setRecord(store.lastHandoff, id.value, result.landed ? undefined : { ...result, key: headsKey(props.status) });
  if (result.landed) toast.success(result.message);
}

function startExclude() {
  excludeRule.value = props.status.pause?.burst?.dir ? `${props.status.pause.burst.dir.replace(/\/+$/, "")}/` : "";
  excluding.value = true;
}

// 这批改动还没落到本机，跳过不动任何文件，只是这批不同步
const undoTip = computed(() => (props.status.pause?.burst?.kind === "delete"
  ? "不跟着删：本机保留这些文件"
  : "不带这批改动过来，远端再改动时重新提示"));

async function resolve(action: HarnessSyncPauseAction, rules?: string[]) {
  const burst = props.status.pause?.burst;
  const result = await run(action, () => resolvePause(id.value, { action, rules }), "处理失败");
  if (!result) return;
  store.apply(result);
  excluding.value = false;
  if (action === "undo") toast.success(burst?.kind === "delete" ? `已跳过：远端删除的 ${burst.files} 个文件在本机保留` : "已跳过这批，远端再改动时重新提示");
  else if (!result.pause) toast.success(result.counts.conflicts ? `已带到本机，${result.counts.conflicts} 个冲突待处理` : "已带到本机，可以让远端重跑刚才的命令");
}

function exclude() {
  return resolve("exclude", [excludeRule.value]);
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

// 块与块横排、排满换行；每块的版式见 alertBlock.vue
.syncAlerts {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

// 块内第二行的按钮与输入框与块等高（22）
.chip {
  @include chipButton;
  height: 22px;
}

.ruleInput {
  @include fieldInput;
  width: 120px;
  height: 22px;
  padding: 0 var(--uiSpace8);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}
</style>
