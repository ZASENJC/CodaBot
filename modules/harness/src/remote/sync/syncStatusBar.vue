<template>
  <section class="syncBar" aria-label="工程同步与联调">
    <template v-if="status">
      <!-- 状态条在终端下方：提醒卡排在它上面，紧贴终端底边 -->
      <syncAlerts :status="status" />
      <div class="barMain">
        <!-- 分支（远端工作树）选择放最左：先看在哪个分支上，再看同步关系 -->
        <worktreeMenu :status="status" />
        <span class="toneDot" :data-tone="tone" :title="stateLabelText" aria-hidden="true" />
        <span class="barText" :title="barTitle">
          <span v-if="stateText" class="stateText">{{ stateText }}</span>{{ barText }}
        </span>
        <button v-if="status.counts.conflicts" type="button" class="count attention" title="联调带文件过来时两边都改过，需要你选保留哪一版；选完前联调的命令不会执行" @click="store.openDetail(id, 'conflict')">冲突 {{ status.counts.conflicts }}</button>
        <button v-if="status.counts.pendingReview" type="button" class="count attention" :title="reviewTitle" @click="store.openDetail(id, 'review')">待审 {{ status.counts.pendingReview }}</button>
        <span v-if="transfer" class="barMeta" :title="transfer">{{ transferShort }}</span>

        <div class="barActions">
          <!-- 两件事各一个按钮：同步只传提交，联调跑命令时自动带上远端刚改的文件 -->
          <syncButton :status="status" />
          <linkButton :status="status" />
          <dropdownMenu placement="top-end" menuLabel="更多操作" @command="onMore">
            <button type="button" class="barIcon" aria-label="更多操作" title="更多">
              <icon-dots :size="15" aria-hidden="true" />
            </button>
            <template #dropdown>
              <dropdownItem v-for="item in buildItems" :key="item.command" :command="item.command" :icon="IconHammer" :disabled="Boolean(busy) || isBuilding" :title="item.title">{{ item.label }}</dropdownItem>
              <dropdownItem v-if="!workspaceOpen" command="openLeft" :icon="IconLayoutSidebarLeftExpand">在左侧 Harness 打开</dropdownItem>
              <dropdownItem v-if="pinnedAway" command="unpin" :icon="IconArrowBackUp">回到工程 {{ baseName(store.workspaceDirectory.value) }}</dropdownItem>
              <dropdownItem command="gitReview" :icon="IconGitCompare">查看远端 Git 改动</dropdownItem>
              <dropdownItem command="reveal" :icon="IconFolderOpen">{{ revealLabel }}</dropdownItem>
              <dropdownItem command="trash" :icon="IconTrash">回收站</dropdownItem>
              <dropdownItem v-if="stopped || !linking" :command="stopped ? 'resume' : 'pause'" :icon="stopped ? IconPlayerPlay : IconPlayerPause" :disabled="Boolean(busy) || status.state === 'offline'" divided :title="stopped ? '重新检查两边的提交，有差异时提醒' : '不再检查两边的提交，也不提醒；重启 Coda 后仍保持'">{{ stopped ? "恢复同步" : "停止同步" }}</dropdownItem>
              <dropdownItem command="settings" :icon="IconSettings" :divided="linking && !stopped">关联设置</dropdownItem>
            </template>
          </dropdownMenu>
        </div>
      </div>
    </template>
    <template v-else>
      <div class="barMain">
        <span class="toneDot" aria-hidden="true" />
        <span class="barText">还没有关联本机工程</span>
        <div class="barActions">
          <button type="button" class="chip primary" title="关联后可以同步 Git 提交，也可以让远端 Agent 在这台电脑上联调" @click="openDialog">关联本机工程…</button>
        </div>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconArrowBackUp, IconDots, IconFolderOpen, IconGitCompare, IconHammer, IconLayoutSidebarLeftExpand, IconPlayerPause, IconPlayerPlay, IconSettings, IconTrash } from "@tabler/icons-vue";
import { useHost } from "../../host";
import { useRemoteSession } from "../remoteSession";
import { requestGitReview } from "../git/gitEntry";
import linkButton from "../link/linkButton.vue";
import { useLinkStore } from "../link/linkStore";
import { requestSyncDialog } from "../syncEntry";
import { pauseBinding, resumeBinding } from "./syncApi";
import { useSyncAction } from "./syncActions";
import syncAlerts from "./syncAlerts.vue";
import syncButton from "./syncButton.vue";
import { syncAndBuild } from "./syncBuild";
import { baseName, normalizePath, pathWithin, stateLabel, syncTone, transferText, userStopped } from "./syncFormat";
import { useSyncStore } from "./syncStore";
import worktreeMenu from "./worktreeMenu.vue";

const props = defineProps<{ hostId: string }>();
const { toast, useWorkspaceFiles, components: { dropdownMenu, dropdownItem } } = useHost();
const session = useRemoteSession();
const store = useSyncStore();
const linkStore = useLinkStore();
const { busy, run } = useSyncAction();

const host = computed(() => session.hosts.value.find(item => item.hostId === props.hostId));
// 点了不在当前工程同步处的终端标签后改看该终端所在的绑定（`syncStore.pin`），否则是当前工程的绑定。
const status = computed(() => store.shownForHost(props.hostId, host.value?.defaultRemoteDir));
// 正在改看别的工程的绑定：「⋯」里给出回到当前工程。
const pinnedAway = computed(() => {
  const pinned = store.pinnedFor(props.hostId);
  return Boolean(store.workspaceDirectory.value && pinned && pinned.binding.bindingId !== store.pickForHost(props.hostId)?.binding.bindingId);
});
const id = computed(() => status.value?.binding.bindingId ?? "");
const tone = computed(() => (status.value ? syncTone(status.value) : "offline"));
const stopped = computed(() => Boolean(status.value && userStopped(status.value)));
const linking = computed(() => Boolean(linkStore.links.value[id.value]?.active));
const transfer = computed(() => (status.value ? transferText(status.value) : ""));
const isBuilding = computed(() => ["syncing", "sending"].includes(store.buildProgress.value[id.value]?.phase ?? ""));
// 本机目录是当前工程本身或其中的子目录时视为已在左侧打开
const workspaceOpen = computed(() => Boolean(status.value && pathWithin(status.value.binding.localDirectory, store.workspaceDirectory.value)));
const reviewTitle = computed(() => `${status.value?.counts.pendingReview ?? 0} 个远端改动命中可执行配置或 Agent 指令文件，确认前本机会话不能发消息；点击审阅`);

const revealLabel = /Mac/i.test(navigator.platform) ? "在访达中打开" : /Win/i.test(navigator.platform) ? "在资源管理器中打开" : "打开文件夹";

// 只在需要注意的状态下用文字点明（其余由状态点与「同步」按钮表达）
const stateLabelText = computed(() => (status.value ? stateLabel(status.value, tone.value) : ""));
const stateText = computed(() => (["paused", "offline", "error"].includes(tone.value) && !stopped.value ? `${stateLabelText.value} · ` : ""));
// 简短标签：本机一侧写当前工程的名字（落在工程子目录时写「工程名/子目录」）；远端只写主机与目录名，完整路径放在悬停提示
const barText = computed(() => {
  const current = status.value;
  if (!current) return "";
  const sub = workspaceOpen.value ? normalizePath(current.binding.localDirectory).slice(normalizePath(store.workspaceDirectory.value).length).replace(/^\//, "") : "";
  const local = workspaceOpen.value ? [baseName(store.workspaceDirectory.value), sub].filter(Boolean).join("/") : baseName(current.binding.localDirectory);
  return `${local} ⇄ ${current.hostAlias}:${baseName(current.binding.remotePath)}`;
});
const barTitle = computed(() => (status.value ? `${stateLabelText.value}\n本机 ${status.value.binding.localDirectory}${workspaceOpen.value ? "（当前工程）" : ""}\n远端 ${status.value.hostAlias}:${status.value.binding.remotePath}` : ""));
const transferShort = computed(() => transfer.value.split(" · ").slice(0, 2).join(" · "));
// 「同步并在本地构建」收在「⋯」里：每个预设一项，没有预设时带去设置
const buildPrefix = "build:";
const buildItems = computed(() => {
  const presets = status.value?.binding.buildPresets ?? [];
  if (!presets.length) return [{ command: "settings", label: "设置本地构建…", title: "还没有构建命令：填好后可以一键同步提交并在本机构建" }];
  return presets.map(item => ({
    command: `${buildPrefix}${item.presetId}`,
    label: presets.length === 1 ? "同步并在本地构建" : `同步并构建「${item.name}」`,
    title: `先把远端提交同步到本机，再让左侧 Harness 在本机执行：${item.command}`,
  }));
});

function openDialog() {
  const remotePath = host.value?.defaultRemoteDir ?? "";
  if (!requestSyncDialog({ hostId: props.hostId, remotePath })) toast.warning("关联界面尚未就绪");
}

function onMore(command: unknown) {
  if (command === "openLeft") void openLeft();
  else if (command === "unpin") store.pin(props.hostId, "");
  else if (command === "gitReview") reviewRemote();
  else if (command === "reveal") reveal();
  else if (command === "trash") store.openDetail(id.value, "trash");
  else if (command === "settings") store.openSettings(id.value);
  else if (command === "pause") void pause();
  else if (command === "resume") void resume();
  else if (typeof command === "string" && command.startsWith(buildPrefix)) startBuild(command.slice(buildPrefix.length));
}

function reviewRemote() {
  const current = status.value;
  if (current && !requestGitReview({ hostId: current.binding.hostId, path: current.binding.remotePath })) toast.warning("审阅界面尚未就绪");
}

function startBuild(presetId: string) {
  const preset = status.value?.binding.buildPresets.find(item => item.presetId === presetId);
  if (status.value && preset) void syncAndBuild(status.value, preset);
}

async function openLeft() {
  if (!status.value || !store.hooks.openWorkspace) return;
  // 绑定落在工程子目录里时打开工程本身
  await store.hooks.openWorkspace(store.projectFor(status.value.binding.localDirectory));
}

function reveal() {
  if (!status.value) return;
  void useWorkspaceFiles(status.value.binding.localDirectory).reveal("").catch(() => toast.error("无法打开本机目录"));
}

async function pause() {
  const result = await run("pause", () => pauseBinding(id.value), "停止同步失败");
  if (result) store.apply(result);
}

async function resume() {
  const result = await run("resume", () => resumeBinding(id.value), "恢复同步失败");
  if (result) store.apply(result);
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

// 终端下方的状态栏（参照 IDE 底部状态栏）：不加底板，单行 28 高，左缘与终端文字对齐。
.syncBar {
  container-type: inline-size;
  display: flex;
  flex-shrink: 0;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: 0 0 0 var(--uiSpace6);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

// 一行放不下（窄侧栏、计数多）时换行，图标按钮始终靠右
.barMain {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4) var(--uiSpace6);
  min-width: 0;
  min-height: 28px;
}

.toneDot { @include toneDot; }

.barText {
  flex: 0 1 auto;
  min-width: 48px;
  overflow: hidden;
  color: var(--uiTextPrimary);
  text-overflow: ellipsis;
  white-space: nowrap;

  .stateText { color: var(--uiTextSecondary); }
}

.barMeta {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextTertiary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.count {
  @include chipButton;
  height: 20px;
  padding: 0 var(--uiSpace6);
  &.attention { color: var(--uiWarningText); background: var(--uiWarningTint); }
}

.barActions {
  display: flex;
  max-width: 100%;
  min-width: 0;
  align-items: center;
  gap: var(--uiSpace2);
  margin-left: auto;
}

.barIcon {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }
}

.chip { @include chipButton; background: var(--uiFillDefault); &.primary { background: var(--uiInkFill); } }
</style>
