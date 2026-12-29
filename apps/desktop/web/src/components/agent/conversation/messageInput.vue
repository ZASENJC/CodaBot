<template>
  <div
    ref="messageInputRef"
    class="messageInput"
    :aria-busy="modelSaving || undefined"
    :style="voiceActive && compact ? { '--voiceLevel': voiceLevel.toFixed(3) } : undefined"
    :class="{
      compact,
      mobileChat,
      draggingAttachments,
      voiceActive,
    }"
    @dragenter.capture="dragEnterAttachments"
    @dragover.capture="dragOverAttachments"
    @dragleave.capture="dragLeaveAttachments"
    @drop.capture="dropAttachments">
    <composerLight v-if="compact && !mobileChat" :live="running" :listening="voiceActive" />
    <div class="composerPassThrough">
      <div v-if="draggingAttachments" class="attachmentDropHint" role="status">
        <icon-paperclip :size="20" aria-hidden="true" />
        <span>松开添加附件</span>
        <small>图片、视频、文档或代码文件</small>
      </div>
      <div v-if="editingId" class="editingBanner"><span>编辑消息</span><actionButton compactTouch :disabled="busy || voiceActive" @click="cancelEdit">取消</actionButton></div>
      <div v-if="showGoalToggle && goalMode && !editingId" class="editingBanner"><span>下条消息将设为会话目标，发送前确认自动续跑上限</span><actionButton compactTouch :disabled="busy || voiceActive" @click="goalMode = false">取消</actionButton></div>
      <div
        v-if="!compact"
        class="senderResizeHandle"
        role="separator"
        aria-orientation="horizontal"
        aria-label="调整输入框高度"
        aria-valuemin="44"
        :aria-valuemax="senderMaxHeight"
        :aria-valuenow="senderHeight"
        tabindex="0"
        title="拖动调整输入框高度"
        @focus="senderHeight = sender?.chatElement.rollBox.clientHeight ?? 44"
        @pointerdown="startSenderResize"
        @pointermove="moveSenderResize"
        @pointerup="stopSenderResize"
        @pointercancel="stopSenderResize"
        @lostpointercapture="stopSenderResize"
        @keydown.up.prevent="setSenderHeight((sender?.chatElement.rollBox.clientHeight ?? 44) + 16)"
        @keydown.down.prevent="setSenderHeight((sender?.chatElement.rollBox.clientHeight ?? 44) - 16)" />
      <attachmentList v-if="draftAttachments.length" class="draftAttachments" :attachments="draftAttachments" :directory="directory" removable restorable :disabled="attachmentLocked" @remove="draftAttachments.splice($event, 1)" @restore="restoreTextAttachment" />
      <div class="senderBody">
        <template v-if="mobileChat">
          <composerLight :live="running" :listening="voiceActive" />
          <div v-if="voiceActive" class="voiceCapsule" aria-hidden="true">
            <span v-for="(level, index) in capsuleWave" :key="index" :style="{ transform: `scaleY(${level})` }" />
          </div>
          <div class="modelSlot"><modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" circle limits :active="active" :disabled="modelDisabled" :fallback="botLastModel" @picked="emit('modelPicked', $event)" /></div>
        </template>
        <div v-else-if="compact" class="modelSlot">
          <slot v-if="nativeModel" name="nativeModel" />
          <modelPopover v-else v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" compact limits hideEffortBadge :active="active" :disabled="modelDisabled" :fallback="botLastModel" @picked="emit('modelPicked', $event)" />
        </div>
        <div class="senderInput" @pointerdown.capture="armVoiceInput" @contextmenu="voiceActive && $event.preventDefault()" @dragstart="voiceActive && $event.preventDefault()">
          <div ref="senderElement" class="senderEditor" @keydown.capture="handleSenderKeydown" @focusin="handleEditorFocus" @click="handleEditorClick"></div>
          <div v-if="voiceActive && !mobileChat" class="voiceOverlay" :class="{ hasTranscript: !!voiceText }" role="status" aria-live="polite">
            <div class="voiceFeedback">
              <span class="voiceWave" aria-hidden="true"><span v-for="(level, index) in voiceWave" :key="index" :style="{ transform: `scaleY(${level})` }" /></span>
              <span class="voiceHint">{{ voiceState === 'starting' ? '正在启动语音识别…' : voiceState === 'listening' ? '开始说话，松开结束' : '正在识别…' }}</span>
            </div>
            <div v-if="voiceText" class="voiceTranscript"><span>{{ voiceText }}</span></div>
          </div>
        </div>
        <div class="senderActionsShell">
          <div class="senderActionsInner">
            <div class="senderActions">
              <modelPopover v-if="!compact" v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" v-model:contextLimit="contextLimit" v-model:outputLimit="outputLimit" limits hideEffortBadge :active="active" :disabled="disabled || voiceActive" />
              <input ref="attachmentInput" type="file" :accept="attachmentAccept" multiple hidden :disabled="attachmentLocked" @change="selectAttachments" />
              <actionButton class="attachButton" iconOnly compactTouch :disabled="attachmentLocked" aria-label="添加附件" title="添加附件" @pointerdown="mobileChat && $event.preventDefault()" @click="attachmentInput?.click()"><icon-paperclip :size="mobileChat ? 20 : 16" aria-hidden="true" /></actionButton>
              <mentionMenu v-if="scope.kind === 'project'" ref="mentionMenuRef" :directory="directory" :active="active" :disabled="locked || !directory" :query="mentionQuery" :editor="senderElement" :currentCanvasId="createCanvasContext?.()?.id" @open="captureMentionPosition" @select="insertMentions" @dismiss="mentionQuery = undefined" />
              <groupMentionMenu v-if="scope.kind === 'bot' && groupMembers.length" ref="groupMentionMenuRef" :members="groupMembers" :active="active" :disabled="locked" :query="mentionQuery" :editor="senderElement" @select="(_member, text) => insertMentionText(text)" @dismiss="mentionQuery = undefined" />
              <skillMenu v-if="scope.kind === 'project'" ref="skillMenuRef" :directory="directory" :active="active" :disabled="locked || !directory" :query="skillQuery" :editor="senderElement" @select="selectSkill" @dismiss="skillQuery = undefined" />
              <slot v-if="!mobileChat && nativeModel" name="nativeThinking" />
              <thinkingSlider
                v-else-if="!mobileChat && showThinkingSlider"
                v-model="reasoningEffort"
                :levels="thinkingLevelsForModel"
                :active="active"
                :disabled="thinkingDisabled"
                @commit="commitThinkingEffort" />
              <slot />
              <contextUsagePopover v-if="!nativeModel && (!mobileChat || hasMobileContextUsage)" v-model:visible="contextMenuVisible" :usage="contextUsage" :stats="stats" :contextWindow="contextWindow" :disabled="voiceActive" />
              <permissionMode v-if="compact && !mobileChat" :disabled="disabled || voiceActive" />
              <tooltipHint
                v-if="showGoalToggle && !mobileChat"
                :content="goalMode ? '已设为会话目标（再次点击取消）' : '设为会话目标（自动多轮推进）'"
                placement="top">
                <actionButton
                  class="goalToggleButton"
                  :class="{ active: goalMode }"
                  iconOnly
                  compactTouch
                  :disabled="goalToggleLocked"
                  :aria-pressed="goalMode"
                  :aria-label="goalMode ? '取消设为会话目标' : '设为会话目标'"
                  @click="goalMode = !goalMode">
                  <icon-target :size="18" aria-hidden="true" />
                </actionButton>
              </tooltipHint>
              <!-- Coda 不放麦克风按钮，按住输入框即可语音输入（占位文字有提示）。 -->
              <actionButton v-if="scope.kind !== 'bot'" class="voiceButton" :class="{ voiceActive }" iconOnly compactTouch :disabled="!voiceSupported || (!voiceActive && locked)" :aria-label="voiceButtonLabel" :aria-pressed="voiceActive" :title="voiceButtonLabel" @click="voiceActive ? cancelVoiceInput() : startVoiceInput()"><icon-microphone :size="18" aria-hidden="true" /></actionButton>
              <actionButton v-if="running && appendReady" class="sendButton stopButton" variant="brand" iconOnly compactTouch :aria-label="translate('停止生成')" :title="translate('停止生成')" @click="emit('stop')">
                <icon-player-stop-filled :size="14" aria-hidden="true" />
              </actionButton>
              <actionButton class="sendButton" :variant="running && !appendReady ? 'brand' : 'ink'" iconOnly compactTouch :disabled="!running && (locked || sendBlocked)" :aria-label="sendLabel" :title="sendLabel" @click="running && !appendReady ? emit('stop') : trySubmit()">
                <icon-player-stop-filled v-if="running && !appendReady" :size="14" aria-hidden="true" />
                <icon-arrow-up v-else :size="16" aria-hidden="true" />
              </actionButton>
            </div>
          </div>
        </div>
      </div>
      <div v-if="mobileChat && voiceActive" class="voiceStage" :class="`intent-${voiceIntent}`">
        <div class="voiceBubble" role="status" aria-live="polite">
          <small>{{ voiceHint }}</small>
          <p v-if="voiceText"><span>{{ voiceText }}</span></p>
        </div>
        <span class="voiceTarget cancelTarget" :class="{ isArmed: voiceIntent === 'cancel' }" aria-hidden="true"><icon-x :size="20" /><small>取消</small></span>
        <span class="voiceTarget textTarget" :class="{ isArmed: voiceIntent === 'text' }" aria-hidden="true"><icon-letter-case :size="20" /><small>转文字</small></span>
      </div>
    </div>
    <teleport v-for="target in draftMentionTargets" :key="target.key" :to="target.element"><mentionThumbnail v-bind="mentionThumbnailProps(target.mention)" :directory="directory"><icon-photo :size="14" /></mentionThumbnail></teleport>
    <mentionContent ref="draftMentionPreview" :mentions="draftMentions" :directory="directory" removable @remove="removeDraftMention" />
  </div>
</template>

<script setup lang="ts">
import { locale, t, translate } from "@coda/i18n/vue";
import { computed, inject, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { IconArrowUp, IconLetterCase, IconMicrophone, IconPaperclip, IconPhoto, IconPlayerStopFilled, IconTarget, IconX } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { documentFormats, getReadableFileMimeType, readableFileAccept } from "@coda/contracts/documentFormats";
import type { AgentContext, AgentMention, AgentStats } from "@coda/contracts/agent/types";
import type { CanvasContext } from "@coda/contracts/canvas";
import { readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import { modelChoices, resolveModelChoice } from "@/stores/settings";
import { supportsThinkingAdjustment } from "@/lib/thinkingLevel";
import modelPopover from "@/components/modelPopover.vue";
import thinkingSlider from "@/components/thinkingSlider.vue";
import actionButton from "@/components/ui/actionButton.vue";
import composerLight from "@/components/ui/composerLight.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import skillMenu from "../skillMenu.vue";
import mentionMenu from "../mentionMenu.vue";
import mentionContent from "../mentionContent.vue";
import mentionThumbnail from "../mentionThumbnail.vue";
import { mentionName, mentionParts, mentionThumbnailProps } from "../mentionText";
import attachmentList from "../attachmentList.vue";
import { checkDraftAttachment, createPastedTextFile, readTextAttachment } from "../textAttachments";
import type { AgentAttachment, AgentMessage } from "../types";
import { useAgentScope } from "../scope";
import contextUsagePopover from "./contextUsage.vue";
import permissionMode from "@/components/bot/permissionMode.vue";
import groupMentionMenu from "@/components/bot/groupMentionMenu.vue";
import { botLastModel, type BotModelPick } from "@/components/bot/botState";
import useVoiceInput from "./useVoiceInput";
import { keyboardOpen, touchInput } from "@/lib/viewport";
import { isLinux, isLinuxWindow, isMobile } from "@/lib/platform";
import { onFileDrop, type ShellFileDropEvent } from "@/lib/fileDrop";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { matchAppShortcut } from "@/lib/appShortcuts";
import xSender, { type AnyTagProps } from "x-sender";
import "x-sender/lib/XSender.css";
import { createXSender, guardXSenderComposition } from "@coda/node-shared/xSenderComposition";

const props = defineProps<{ localKernel?: "codex" | "codexCoda" | "agy"; active: boolean; disabled: boolean; modelSaving?: boolean; busy: boolean; remoteRunning: boolean; sendBlocked?: boolean; appendable?: boolean; deletingId?: string; directory?: string; contextUsage?: AgentContext; stats?: AgentStats; contextWindow: number; placeholder?: string; inputHistory?: string[]; showGoalToggle?: boolean; goalToggleDisabled?: boolean }>();
const emit = defineEmits<{ submit: []; stop: []; openKeyboard: []; modelPicked: [pick: BotModelPick] }>();
const selectedModel = defineModel<string>("selectedModel", { required: true });
const reasoningEffort = defineModel<string>("reasoningEffort", { required: true });
const contextLimit = defineModel<number | undefined>("contextLimit");
const outputLimit = defineModel<number | undefined>("outputLimit");
const editingId = defineModel<string>("editingId");
const recording = defineModel<boolean>("voiceActive", { default: false });
const restoringAttachment = defineModel<boolean>("restoringAttachment", { default: false });
const goalMode = defineModel<boolean>("goalMode", { default: false });
const createCanvasContext = inject<(() => CanvasContext | undefined) | undefined>("canvas", undefined);
// bot 的会话不在工程里，不提供工程内的节点提及与技能选择。
const scope = useAgentScope();
// Coda 的输入框是一横条：左边模型图标，中间输入，右边上下文、语音和发送；高度跟随内容。附件仍可粘贴或拖入。
const compact = scope.kind === "bot";
const mobileChat = isMobile && compact;
const selectedModelChoice = computed(() =>
  resolveModelChoice(readNodeModelId(selectedModel.value), modelChoices.value),
);
const thinkingLevelsForModel = computed(() => selectedModelChoice.value?.reasoningLevels);
const showThinkingSlider = computed(() =>
  Boolean(selectedModelChoice.value && supportsThinkingAdjustment(thinkingLevelsForModel.value)),
);
const draftAttachments = ref<AgentAttachment[]>([]);
const attachmentInput = ref<HTMLInputElement>();
const draggingAttachments = ref(false);
let attachmentDragDepth = 0;
let shellDropPaths: string[] = [];
let shellDragging = false;
let unmounted = false;
let stopShellFileDrop: (() => void) | undefined;
const shellMediaMimeTypes: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif",
  avif: "image/avif", apng: "image/apng", bmp: "image/bmp", svg: "image/svg+xml", ico: "image/x-icon",
  mp4: "video/mp4", m4v: "video/mp4", webm: "video/webm", mov: "video/quicktime", mkv: "video/x-matroska",
  avi: "video/x-msvideo", flv: "video/x-flv", ts: "video/mp2t", mts: "video/mp2t", m2ts: "video/mp2t",
  wmv: "video/x-ms-wmv", mpg: "video/mpeg", mpeg: "video/mpeg", "3gp": "video/3gpp", ogv: "video/ogg",
  mp3: "audio/mpeg", wav: "audio/wav", ogg: "audio/ogg", opus: "audio/ogg", flac: "audio/flac",
  m4a: "audio/mp4", aac: "audio/aac",
};
// 对齐后端 importLocal.rs 实际允许的文本后缀白名单（图片、音视频、24 种文档及以下文本后缀）。
const shellImportableTextExts = new Set([
  "txt", "md", "markdown", "csv", "log", "json", "xml", "html", "css", "js", "ndjson",
]);
const nativeModel = computed(() => props.localKernel === "agy" || props.localKernel === "codex");
const attachmentAccept = computed(() => {
  const media = props.localKernel === "codexCoda" ? "image/*" : props.localKernel ? "image/*,audio/*" : "image/*,video/*,audio/*";
  return `${media},${readableFileAccept}`;
});
const draftMentions = ref<AgentMention[]>([]);
const draftMentionTargets = shallowRef<{ key: symbol; element: HTMLElement; mention: AgentMention }[]>([]);
const draftMentionPreview = ref<InstanceType<typeof mentionContent>>();
type DraftSnapshot = { model: AnyTagProps[][] | undefined; mentions: AgentMention[]; attachments: AgentAttachment[] };
let editDraft: DraftSnapshot | undefined;
// 编辑器还没建好时要填回的草稿（对话视图刚挂载就恢复），建好后填入。
let pendingDraft: DraftSnapshot | undefined;
let restorePromise: Promise<void> | undefined;
let sender: xSender | undefined;
const messageInputRef = ref<HTMLElement>();
const senderElement = ref<HTMLElement>();
const skillMenuRef = ref<InstanceType<typeof skillMenu>>();
const skillQuery = ref<string>();
const mentionMenuRef = ref<InstanceType<typeof mentionMenu>>();
const groupMentionMenuRef = ref<InstanceType<typeof groupMentionMenu>>();
const groupMembers = computed(() => scope.groupMembers?.() ?? []);
const mentionQuery = ref<string>();
let mentionPosition: { node: ReturnType<xSender["getCurrentNode"]>; remove: number } | undefined;
let insertingMentions = false;
let suppressMentionDepth = 0;
let suppressedMentionUntilEdit = false;

async function resetWithoutMentionTrigger(
  instance: xSender,
  config?: Parameters<xSender["reset"]>[0],
  afterReset?: () => void,
) {
  suppressMentionDepth++;
  suppressedMentionUntilEdit = true;
  mentionQuery.value = undefined;
  mentionPosition = undefined;
  try {
    await instance.reset(config);
    afterReset?.();
    await instance.nextTick();
  } finally {
    mentionQuery.value = undefined;
    mentionPosition = undefined;
    suppressMentionDepth--;
    if (suppressMentionDepth === 0) suppressedMentionUntilEdit = Boolean(getDraftContent().trim());
  }
}
const senderHeight = ref(44);
const senderMaxHeight = ref(Math.max(44, window.innerHeight / 2));
let senderResize: { pointerId: number; y: number; height: number } | undefined;
const contextMenuVisible = ref(false);
const hasMobileContextUsage = computed(() => (
  (props.contextUsage?.tokens ?? 0) > 0
  || ((props.stats?.tokens.input ?? 0) + (props.stats?.tokens.output ?? 0) + (props.stats?.tokens.cacheRead ?? 0) + (props.stats?.tokens.cacheWrite ?? 0)) > 0
));
const running = computed(() => props.busy || props.remoteRunning);
// 配置保存由 sendBlocked 拦截提交。禁用再启用编辑器会把焦点从模型菜单抢走。
const modelDisabled = computed(() => props.disabled || voiceActive.value || (compact && running.value));
const thinkingDisabled = computed(() => (compact ? modelDisabled.value : props.disabled || voiceActive.value));
function commitThinkingEffort(value: string) {
  const modelId = readNodeModelId(selectedModel.value);
  if (!modelId) return;
  emit("modelPicked", {
    modelId,
    thinkingLevel: value,
    contextWindow: contextLimit.value,
    maxOutputTokens: outputLimit.value,
  });
}
// appendable：回复进行中仍可输入并追加文字（Coda），附件要等回复结束。
const locked = computed(() => props.disabled || (running.value && !props.appendable) || props.deletingId !== undefined || restoringAttachment.value || voiceActive.value);
const attachmentLocked = computed(() => locked.value || running.value);
const hasDraft = ref(false);
// 回复中输入了文字时发送键改为追加，清空输入后恢复为停止。
const appendReady = computed(() => running.value && !!props.appendable && hasDraft.value);
const sendLabel = computed(() => running.value ? appendReady.value ? translate("追加消息") : translate("停止生成")
  : editingId.value ? translate("重发消息") : goalMode.value && props.showGoalToggle ? "设为目标并发送" : translate("发送消息"));
const { voiceSupported, voiceState, voiceText, voiceActive, voiceButtonLabel, voiceLevel, voiceIntent, armVoiceInput, startVoiceInput, clearVoicePress, cancelVoiceInput } = useVoiceInput({
  getSender: () => sender,
  active: () => props.active,
  disabled: () => props.disabled,
  locked: () => locked.value,
  onStart() {
    mentionQuery.value = undefined;
    skillQuery.value = undefined;
    contextMenuVisible.value = false;
  },
  capsule: mobileChat,
  onSend: () => trySubmit(),
});
const voiceHint = computed(() => {
  if (voiceState.value === "starting") return translate("正在启动语音识别…");
  if (voiceState.value === "stopping") return translate("正在识别…");
  if (voiceIntent.value === "cancel") return translate("松开取消");
  if (voiceIntent.value === "text") return translate("松开转为文字");
  return voiceText.value ? translate("松开发送") : translate("正在听，松开发送");
});
// 页面其他部分（卡牌带）在手机语音模式下让位：根元素挂一个类，避免把状态一路往上传。
if (mobileChat) {
  watch(voiceActive, active => document.documentElement.classList.toggle("codaVoiceCapsule", active));
  onBeforeUnmount(() => { if (voiceActive.value) document.documentElement.classList.remove("codaVoiceCapsule"); });
}
const goalToggleLocked = computed(() => Boolean(props.goalToggleDisabled || props.disabled || voiceActive.value || running.value || editingId.value !== undefined));
watch(goalToggleLocked, disabled => {
  if (disabled && goalMode.value) goalMode.value = false;
});

// 声纹：录音时定时取一次音量推入历史，波形从右向左流动；中间的柱子略高，两端收窄。
const voiceWaveSize = 24;
const voiceWaveInterval = 70;
const voiceHistory = ref<number[]>(Array(voiceWaveSize).fill(0));
const voiceWave = computed(() => voiceHistory.value.map((level, index) => {
  const taper = 0.55 + 0.45 * Math.sin(Math.PI * (index + 0.5) / voiceWaveSize);
  return Math.max(0.12, Math.min(1, level * taper * 1.15));
}));
// 胶囊里的声纹：取最近 15 个音量，中间高两侧低，跟着音量实时起伏。
const capsuleWave = computed(() => voiceHistory.value.slice(-15).map((level, index, list) => {
  const taper = 0.45 + 0.55 * Math.sin(Math.PI * (index + 0.5) / list.length);
  return Math.max(0.16, Math.min(1, level * taper * 1.3));
}));
let voiceWaveTimer: ReturnType<typeof setInterval> | undefined;
watch(voiceActive, active => {
  clearInterval(voiceWaveTimer);
  voiceWaveTimer = undefined;
  voiceHistory.value = Array(voiceWaveSize).fill(0);
  if (active) voiceWaveTimer = setInterval(() => { voiceHistory.value = [...voiceHistory.value.slice(1), voiceLevel.value]; }, voiceWaveInterval);
});
onBeforeUnmount(() => {
  unmounted = true;
  stopShellFileDrop?.();
  stopShellFileDrop = undefined;
  clearInterval(voiceWaveTimer);
});
function inputPlaceholder() {
  if (props.placeholder) return props.placeholder;
  if (scope.kind === "bot") return translate(voiceSupported ? "输入消息，长按语音输入…" : "输入消息…");
  return translate(voiceSupported ? "输入消息，长按语音输入，@ 提及节点输出…" : "输入消息，@ 提及节点输出…");
}
watch(voiceActive, value => { recording.value = value; }, { flush: "sync" });
watch(() => props.placeholder, () => sender?.updateConfig({ placeholder: inputPlaceholder() }));
watch(locale, () => {
  if (!sender) return;
  sender.updateConfig({ placeholder: inputPlaceholder() });
  sender.chatElement.richText.setAttribute("aria-label", translate("消息"));
  for (const line of sender.chatEditor.NODES) for (const tag of line.children) {
    if (tag.type === "Mention") tag.$el.setAttribute("aria-label", t`预览 ${tag.name}`);
  }
});
function setEditorEnabled(instance: xSender, enabled: boolean) {
  if (enabled) instance.enable();
  else instance.disable();
}

watch([locked, () => props.active], ([locked, active]) => {
  if (!active || locked) resetAttachmentDrag();
  if (sender) setEditorEnabled(sender, active && !locked);
});
watch(() => props.active, active => {
  if (!active) {
    contextMenuVisible.value = false;
    mentionQuery.value = undefined;
    mentionPosition = undefined;
  }
}, { flush: "sync" });

function handleEditorFocus(event: FocusEvent) {
  if (!props.active || (!isMobile && !touchInput.value)) return;
  if (event.relatedTarget instanceof Node && senderElement.value?.contains(event.relatedTarget)) return;
  emit("openKeyboard");
}

function handleEditorClick() {
  if (props.active && (isMobile || touchInput.value) && !keyboardOpen.value) emit("openKeyboard");
  if (historyIndex < 0) suppressedMentionUntilEdit = false;
  if (scope.kind === "bot" && groupMembers.value.length) void sender?.nextTick(() => updateMentionQuery());
}

watch(keyboardOpen, open => {
  if (open && props.active && senderElement.value?.contains(document.activeElement)) emit("openKeyboard");
});

// x-sender 1.4.6 在 input 后经 requestAnimationFrame 才把 DOM 文字同步到 Write.text；
// 输入或上屏后紧跟按回车发送时，Write.text 可能还是上一帧的旧值（空框时为空串导致首次回车静默不发送），直接回读已挂载节点的实时文字。
function readDraftModel(instance: xSender): AnyTagProps[][] {
  return instance.getModel().map((line, lineIndex) => line.map((tag, tagIndex) => {
    if (tag.type !== "Write") return tag;
    const live = instance.chatEditor.NODES[lineIndex]?.children[tagIndex];
    return live?.type === "Write" && live.$el.isConnected
      ? { ...tag, text: (live.$el.textContent ?? "").replaceAll("\ufeff", "") }
      : tag;
  }));
}

function getDraftContent() {
  if (!sender) return "";
  return readDraftModel(sender).map((line, lineIndex) => line.map((tag, tagIndex) => {
    if (tag.type === "Mention") return `{{mention:${tag.id}}}`;
    if (tag.type === "Write") return tag.text;
    return sender?.chatEditor.NODES[lineIndex]?.children[tagIndex]?.$el.textContent ?? "";
  }).join("")).join("\n").replace(/[\ufeff\u200b]/g, "");
}

function captureMentionPosition() {
  const node = sender?.getCurrentNode();
  mentionPosition = node?.instance?.$el.isConnected ? { node: { ...node }, remove: mentionQuery.value === undefined ? 0 : mentionQuery.value.length + 1 } : undefined;
  skillQuery.value = undefined;
}

function textBeforeCursor(): string {
  const current = sender?.getCurrentNode();
  return current?.instance?.type === "Write" ? current.instance.text.slice(0, current.offset) : "";
}

function updateMentionQuery() {
  if (!sender || insertingMentions || suppressMentionDepth > 0 || suppressedMentionUntilEdit || historyIndex >= 0 || sender.chatEditor.isComposition || !sender.chatElement.richText.contains(sender.getSelection().anchorNode)) return;
  if (scope.kind === "bot" && !groupMembers.value.length) {
    mentionQuery.value = undefined;
    return;
  }
  const before = textBeforeCursor();
  const pattern = scope.kind === "bot" ? /(?:^|[^\w@＠])[@＠]([^\s@＠]*)$/ : /(?:^|[^\w@])@([^\s@]*)$/;
  mentionQuery.value = pattern.exec(before)?.[1];
  if (mentionQuery.value !== undefined) captureMentionPosition();
}

function handleSenderKeydown(event: KeyboardEvent) {
  const id = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>("[data-agent-mention]")?.dataset.agentMention : undefined;
  if (id && (!isLinux || (!event.isComposing && event.keyCode !== 229)) && ["Enter", " "].includes(event.key)) {
    event.preventDefault();
    event.stopPropagation();
    draftMentionPreview.value?.preview(id);
    return;
  }
  if (mentionMenuRef.value?.handleKeydown(event)) return;
  if (groupMentionMenuRef.value?.handleKeydown(event)) return;
  skillMenuRef.value?.handleKeydown(event);
  if (!event.defaultPrevented) browseInputHistory(event);
}

// Coda 输入框：输入框为空时按上方向键回填上一条发送过的消息，继续按上下键前后翻看，翻过最新一条回到空白。
// 回填内容被改动后不再翻看，方向键恢复为移动光标。编辑器模型要到下一帧才同步输入，
// 所以原生 input 事件一到就结束翻看，判空也读编辑区当前文字，避免覆盖刚输入还没同步的内容。
// ACT: 历史只取当前会话主人发过的文字；回填的多行消息里上下键用于翻看而不是换行移动光标，需要时先改动内容。
let historyIndex = -1;
function endHistoryBrowsing() {
  historyIndex = -1;
  suppressedMentionUntilEdit = false;
}
function browseInputHistory(event: KeyboardEvent) {
  if (scope.kind !== "bot" || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
  if (event.isComposing || (isLinux && event.keyCode === 229) || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
  const history = props.inputHistory ?? [];
  if (!history.length || locked.value || editingId.value || !sender) return;
  const draft = getDraftContent();
  const browsing = historyIndex >= 0 && historyIndex < history.length && draft === history[historyIndex];
  if (!browsing) {
    historyIndex = -1;
    const liveText = sender.chatElement.richText.textContent?.replace(/[\ufeff\u200b]/g, "").trim();
    if (event.key === "ArrowDown" || draft.trim() || liveText || draftMentions.value.length) return;
  }
  const next = event.key === "ArrowUp"
    ? (browsing ? Math.max(historyIndex - 1, 0) : history.length - 1)
    : historyIndex + 1;
  event.preventDefault();
  event.stopPropagation();
  historyIndex = next < history.length ? next : -1;
  const text = historyIndex >= 0 ? history[historyIndex]! : "";
  const instance = sender;
  void resetWithoutMentionTrigger(
    instance,
    { clearHistory: false, chatNode: text.split("\n").map(line => [{ type: "Write", text: line }]) },
    () => {
      hasDraft.value = !!text.trim();
      if (sender === instance) instance.focus("last");
    },
  );
}

async function insertMentions(mentions: AgentMention[]) {
  const instance = sender;
  if (!instance || locked.value || !props.active) return;
  const currentIds = new Set(instance.getTagData().mention.map(item => item.id));
  if (currentIds.size + mentions.length > 20) return toast.warning("每条消息最多提及 20 个输出");
  insertingMentions = true;
  try {
    if (mentionPosition?.node.instance.$el.isConnected) mentionPosition.node.instance.focus(mentionPosition.node.offset);
    else instance.focus("last");
    if (mentionPosition?.remove) await instance.backspace(-mentionPosition.remove);
    for (const mention of mentions) {
      if (sender !== instance || !props.active) break;
      draftMentions.value.push(mention);
      await instance.setMention({ id: mention.id, name: mentionName(mention) });
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "添加提及失败");
  } finally {
    mentionQuery.value = undefined;
    mentionPosition = undefined;
    insertingMentions = false;
  }
}

async function insertMentionText(insertText: string) {
  const instance = sender;
  if (!instance || locked.value || !props.active) return;
  insertingMentions = true;
  try {
    if (mentionPosition?.node.instance.$el.isConnected) mentionPosition.node.instance.focus(mentionPosition.node.offset);
    else instance.focus("last");
    if (mentionPosition?.remove) await instance.backspace(-mentionPosition.remove);
    if (sender === instance && props.active) {
      await instance.setText(insertText);
      hasDraft.value = !!getDraftContent().trim();
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "添加提及失败");
  } finally {
    mentionQuery.value = undefined;
    mentionPosition = undefined;
    insertingMentions = false;
  }
}

async function removeDraftMention(id: string) {
  if (!locked.value) await sender?.removeMention([id]);
}

async function selectSkill(name: string) {
  const instance = sender;
  if (!instance || locked.value) return;
  const model = readDraftModel(instance);
  const first = model[0]?.[0];
  if (first?.type === "Write") first.text = `/skill:${name} ${first.text.replace(skillQuery.value !== undefined ? /^\/\S*/ : /^\s*\/skill:\S+(?:\s+|$)/, "")}`;
  if (!model.length) model.push([]);
  if (first?.type !== "Write") model[0]!.unshift({ type: "Write", text: `/skill:${name} ` });
  skillQuery.value = undefined;
  mentionMenuRef.value?.closeMenu();
  await resetWithoutMentionTrigger(instance, { clearHistory: false, chatNode: model }, () => {
    hasDraft.value = !!getDraftContent().trim();
    if (sender === instance) instance.focus("last");
  });
}

type FillPromptOptions = {
  append?: boolean;
  accept?: () => boolean;
  attachments?: AgentAttachment[];
};

function promptToLines(prompt: string): AnyTagProps[][] {
  return prompt.split("\n").map(line => [{ type: "Write", text: line }]);
}

function mergePromptLines(base: AnyTagProps[][] | undefined, next: AnyTagProps[][]): AnyTagProps[][] {
  if (!base || !modelHasContent(base)) return next;
  return [...base, [{ type: "Write", text: "" }], ...next];
}

async function fillPrompt(prompt: string, optionsOrAttachments?: FillPromptOptions | AgentAttachment[]): Promise<boolean> {
  if (restorePromise) await restorePromise;
  if (locked.value) return false;
  const options: FillPromptOptions = Array.isArray(optionsOrAttachments)
    ? { attachments: optionsOrAttachments }
    : (optionsOrAttachments ?? {});
  if (options.accept && !options.accept()) return false;
  const append = Boolean(options.append);
  if (append && editingId.value !== undefined) return false;
  const instance = sender;
  if (!instance && !append) return false;
  const promptLines = promptToLines(prompt);
  historyIndex = -1;
  if (options.attachments) {
    draftAttachments.value = append
      ? [...draftAttachments.value, ...options.attachments]
      : [...options.attachments];
  } else if (!append) {
    draftMentions.value = [];
  }
  if (!instance) {
    pendingDraft = {
      model: mergePromptLines(pendingDraft?.model, promptLines),
      mentions: pendingDraft?.mentions ?? [...draftMentions.value],
      attachments: pendingDraft?.attachments ?? [...draftAttachments.value],
    };
    hasDraft.value = Boolean(modelHasContent(pendingDraft.model));
    return true;
  }
  const nextModel = append && hasUserDraft()
    ? mergePromptLines(readDraftModel(instance), promptLines)
    : promptLines;
  await resetWithoutMentionTrigger(instance, { clearHistory: false, chatNode: nextModel }, () => {
    hasDraft.value = Boolean(getDraftContent().trim() || prompt.trim());
    if (sender === instance) {
      setEditorEnabled(instance, props.active && !locked.value);
      instance.focus("last");
    }
  });
  return true;
}

async function editMessage(item: AgentMessage) {
  const instance = sender;
  if (!instance || locked.value || props.remoteRunning || item.role !== "user") return;
  historyIndex = -1;
  if (!editingId.value) {
    editDraft = {
      model: readDraftModel(instance),
      mentions: [...draftMentions.value],
      attachments: [...draftAttachments.value],
    };
  }
  editingId.value = item.id;
  draftMentions.value = [...item.mentions ?? []];
  draftAttachments.value = [...item.attachments ?? []];
  mentionMenuRef.value?.closeMenu();
  groupMentionMenuRef.value?.closeMenu();
  const model: AnyTagProps[][] = item.content.split("\n").map(line => mentionParts(line, item.mentions).map(part => part.mention
    ? { type: "Mention", id: part.mention.id, name: mentionName(part.mention) } : { type: "Write", text: part.text }));
  await resetWithoutMentionTrigger(instance, { chatNode: model }, () => {
    if (sender === instance) instance.focus("last");
  });
}

async function restoreEditingDraft() {
  const draft = editDraft;
  editDraft = undefined;
  editingId.value = undefined;
  draftMentions.value = draft?.mentions ?? [];
  draftAttachments.value = draft?.attachments ?? [];
  if (sender) await resetWithoutMentionTrigger(sender, { chatNode: draft?.model });
}

async function cancelEdit() {
  if (props.busy || props.deletingId !== undefined || voiceActive.value) return;
  clearVoicePress();
  await restoreEditingDraft();
}

function setSenderHeight(height: number) {
  if (!sender) return;
  senderMaxHeight.value = Math.max(44, window.innerHeight / 2);
  senderHeight.value = Math.max(44, Math.min(senderMaxHeight.value, Math.round(height)));
  sender.chatElement.rollBox.style.height = `${senderHeight.value}px`;
}

function startSenderResize(event: PointerEvent) {
  if (event.button !== 0 || senderResize || !sender || voiceActive.value) return;
  event.preventDefault();
  senderResize = { pointerId: event.pointerId, y: event.clientY, height: sender.chatElement.rollBox.getBoundingClientRect().height };
  senderHeight.value = senderResize.height;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}

function moveSenderResize(event: PointerEvent) {
  if (senderResize?.pointerId !== event.pointerId) return;
  setSenderHeight(senderResize.height + senderResize.y - event.clientY);
}

function stopSenderResize(event: PointerEvent) {
  if (senderResize?.pointerId === event.pointerId) senderResize = undefined;
}

async function restoreTextAttachment(index: number) {
  const instance = sender;
  const attachment = draftAttachments.value[index];
  if (!instance || attachmentLocked.value || !props.active || attachment?.mimeType !== "text/plain") return;
  restoringAttachment.value = true;
  try {
    const text = await readTextAttachment(attachment, props.directory);
    if (sender !== instance || !props.active || props.disabled || !draftAttachments.value.includes(attachment)) return;
    instance.focus("last");
    await instance.setText(`${instance.isEmpty(false) ? "" : "\n"}${text}`);
    if (sender === instance) draftAttachments.value = draftAttachments.value.filter(item => item !== attachment);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "还原文本附件失败，请重试");
  } finally {
    restoringAttachment.value = false;
  }
}

const standaloneCfTokenPattern = /^[A-Za-z0-9_-]{40}$/;
const hexHash40Pattern = /^[0-9a-fA-F]{40}$/;
const labeledCfSecretPattern = /(?:cfApiToken|cf_api_token|CLOUDFLARE_API_TOKEN|coda_ws_agent_|ADMIN_SECRET)\s*[:=]\s*["']?[A-Za-z0-9_-]{16,}/i;

function looksLikeCloudflareToken(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return false;
  if (labeledCfSecretPattern.test(trimmed)) return true;
  if (standaloneCfTokenPattern.test(trimmed) && !hexHash40Pattern.test(trimmed)) {
    return /[A-Z]/.test(trimmed) && /[a-z]/.test(trimmed) && /\d/.test(trimmed);
  }
  return false;
}

function trySubmit() {
  if (props.sendBlocked) return;
  if (looksLikeCloudflareToken(getDraftContent())) {
    toast.warning("检测到疑似 Cloudflare API Token 或密钥：为防泄露已拦截发送，请等待预检卡片弹出后在密码框内提交");
    return;
  }
  emit("submit");
}

function pasteAttachments(event: ClipboardEvent) {
  const pastedText = event.clipboardData?.getData("text/plain") ?? "";
  if (looksLikeCloudflareToken(pastedText)) {
    event.preventDefault();
    event.stopImmediatePropagation();
    toast.warning("检测到疑似 Cloudflare API Token 或密钥：请勿在聊天框粘贴密钥，请等待预检卡片弹出后在密码框内提交");
    return;
  }
  // 回复进行中不收附件，粘贴照常作为文字进入输入框。
  if (props.busy) return;
  const files = Array.from(event.clipboardData?.files ?? []);
  if (!files.length) {
    try {
      const file = createPastedTextFile(pastedText);
      if (file) files.push(file);
    } catch (error) {
      event.preventDefault();
      event.stopImmediatePropagation();
      toast.warning(error instanceof Error ? error.message : "无法添加文本附件");
      return;
    }
  }
  if (!files.length) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  addAttachments(files);
}

function selectAttachments(event: Event) {
  const input = event.target as HTMLInputElement;
  addAttachments(Array.from(input.files ?? []));
  input.value = "";
}

function resetAttachmentDrag() {
  attachmentDragDepth = 0;
  shellDragging = false;
  shellDropPaths = [];
  draggingAttachments.value = false;
}

function hitMessageInput(event: ShellFileDropEvent): boolean {
  const container = messageInputRef.value;
  if (!container || !props.active || attachmentLocked.value || voiceActive.value) return false;
  const ratio = window.devicePixelRatio || 1;
  const hit = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(hit && container.contains(hit));
}

async function importShellDroppedFiles(paths: string[], directory: string) {
  const files = useWorkspaceFiles(directory);
  const attachments = draftAttachments.value;
  const canAttach = () => !unmounted && props.active && !attachmentLocked.value
    && attachments === draftAttachments.value && (props.directory || scope.directory()) === directory;
  for (const source of paths) {
    if (!canAttach()) break;
    if (draftAttachments.value.length >= 20) {
      toast.warning("每条消息最多添加 20 个附件");
      break;
    }
    const name = source.split(/[\\/]/).filter(Boolean).pop() ?? source;
    const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
    if (!ext) {
      toast.warning(`${name}：暂不支持拖入文件夹或没有扩展名的文件`);
      continue;
    }
    const mimeType = getReadableFileMimeType(name) ?? shellMediaMimeTypes[ext];
    if (!mimeType) {
      toast.warning("只支持图片、视频、音频和受支持的文本或文档文件");
      continue;
    }
    const importableByShell = Object.hasOwn(shellMediaMimeTypes, ext)
      || Object.hasOwn(documentFormats, ext)
      || shellImportableTextExts.has(ext);
    if (!importableByShell) {
      toast.warning(`${name}：桌面拖入暂不支持此文件后缀，请点击附件按钮选择`);
      continue;
    }
    const tempDir = `codaDropTmp-${crypto.randomUUID()}`;
    let created = false;
    try {
      await files.mkdir(tempDir);
      created = true;
      const copied = await files.importLocal(source, `${tempDir}/${crypto.randomUUID()}.${ext}`);
      if (!copied.size || copied.size > 100 * 1024 * 1024) {
        toast.warning("附件不能为空且不能超过 100 MB");
        continue;
      }
      if (mimeType === "text/plain" && copied.size > 400000) {
        toast.warning("文本附件不能超过 400000 字节");
        continue;
      }
      const bytes = await files.read(copied.path);
      if (!canAttach()) break;
      addAttachments([new File([bytes], name, { type: mimeType })]);
    } catch (error) {
      if (!unmounted) toast.warning(error instanceof Error ? error.message : `读取 ${name} 失败`);
    } finally {
      if (created) await files.remove(tempDir, true).catch(() => {});
    }
  }
}

function handleShellFileDrop(event: ShellFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    shellDragging = false;
    if (attachmentDragDepth === 0) draggingAttachments.value = false;
    return;
  }
  const inside = hitMessageInput(event);
  if (event.phase === "enter" || event.phase === "over") {
    shellDragging = inside;
    if (inside) draggingAttachments.value = true;
    else if (attachmentDragDepth === 0) draggingAttachments.value = false;
    return;
  }
  const paths = event.paths.length ? event.paths : shellDropPaths;
  shellDropPaths = [];
  shellDragging = false;
  if (attachmentDragDepth === 0) draggingAttachments.value = false;
  if (!inside || !paths.length) return;
  const directory = props.directory || scope.directory();
  if (!directory) {
    toast.warning("当前工作区未就绪，暂无法添加本地附件");
    return;
  }
  void importShellDroppedFiles(paths, directory);
}

if (isLinuxWindow) {
  stopShellFileDrop = onFileDrop(handleShellFileDrop);
}

function dragEnterAttachments(event: DragEvent) {
  if (!event.dataTransfer?.types.includes("Files")) return;
  attachmentDragDepth++;
  dragOverAttachments(event);
}

function dragOverAttachments(event: DragEvent) {
  if (!event.dataTransfer?.types.includes("Files")) return;
  event.preventDefault();
  event.stopPropagation();
  draggingAttachments.value = !attachmentLocked.value && props.active;
  if (draggingAttachments.value) attachmentDragDepth = Math.max(1, attachmentDragDepth);
  event.dataTransfer.dropEffect = draggingAttachments.value ? "copy" : "none";
}

function dragLeaveAttachments(event: DragEvent) {
  if (!attachmentDragDepth) return;
  event.stopPropagation();
  if (--attachmentDragDepth === 0 && !shellDragging) resetAttachmentDrag();
}

function dropAttachments(event: DragEvent) {
  resetAttachmentDrag();
  const files = Array.from(event.dataTransfer?.files ?? []);
  if (!files.length) return;
  event.preventDefault();
  event.stopPropagation();
  addAttachments(files);
}

function addAttachments(files: File[]) {
  if (attachmentLocked.value) return;
  for (const file of files) {
    const checked = checkDraftAttachment(file);
    if ("error" in checked) {
      toast.warning(checked.error);
      continue;
    }
    if (draftAttachments.value.length >= 20) {
      toast.warning("每条消息最多添加 20 个附件");
      break;
    }
    draftAttachments.value.push({ name: file.name, path: "", mimeType: checked.mimeType, file });
  }
}

watch(senderElement, (element, _previous, onCleanup) => {
  if (!element) return;
  // 对话异步打开时，用户可能已在别处输入（如在卡牌上改名），此时不抢焦点。
  const typing = document.activeElement instanceof HTMLInputElement || document.activeElement instanceof HTMLTextAreaElement || (document.activeElement as HTMLElement | null)?.isContentEditable;
  const instance = createXSender(element, {
    autoFocus: props.active && !typing && !touchInput.value,
    placeholder: inputPlaceholder(),
    chatStyle: { minHeight: compact ? "40px" : "44px", maxHeight: "50vh", fontSize: "14px", lineHeight: "24px" },
    keyboardSendFun: event => {
      if (event.key !== "Enter" || event.shiftKey || event.altKey || event.isComposing || event.keyCode === 229) return false;
      // 从文档提问区回车加入草稿会转移焦点，按住同一个键不能继续发送或改写草稿。
      if (event.repeat) {
        event.preventDefault();
        return false;
      }
      return !touchInput.value || event.ctrlKey || event.metaKey;
    },
    keyboardWrapFun: event => event.key === "Enter" && !event.isComposing && (!isLinux || event.keyCode !== 229) && (event.shiftKey || event.altKey || touchInput.value && !event.ctrlKey && !event.metaKey),
  });
  sender = instance;
  const stopCompositionGuard = guardXSenderComposition(instance, {
    isAppShortcut: event => Boolean(matchAppShortcut(event)),
  });
  if (!props.active || locked.value) instance.disable();
  instance.bus.on("agentConversation", xSender.EventSet.EVENT_COMMON_SEND, () => trySubmit());
  instance.bus.on("agentConversation", xSender.EventSet.EVENT_COMMON_CHANGE, () => {
    if (suppressMentionDepth === 0 && !insertingMentions) endHistoryBrowsing();
    skillQuery.value = /^\/([^\s/]*)$/.exec(instance.getText())?.[1];
    hasDraft.value = !!getDraftContent().trim();
    const targets: typeof draftMentionTargets.value = [];
    for (const line of instance.chatEditor.NODES) for (const tag of line.children) {
      if (tag.type !== "Mention") continue;
      tag.$el.dataset.agentMention = tag.id;
      tag.$el.setAttribute("role", "button");
      tag.$el.setAttribute("tabindex", "0");
      tag.$el.setAttribute("aria-label", t`预览 ${tag.name}`);
      const mention = draftMentions.value.find(item => item.id === tag.id);
      if (!mention || !mentionThumbnailProps(mention).thumbnail) continue;
      const content = tag.$el.querySelector<HTMLElement>(".chat-tag-mention");
      if (!content) continue;
      let element = content.querySelector<HTMLElement>(".agentMentionThumbnail");
      if (!element) {
        element = document.createElement("span");
        element.className = "agentMentionThumbnail";
        const label = document.createElement("span");
        label.className = "agentMentionLabel";
        label.textContent = content.textContent;
        content.replaceChildren(element, label);
      }
      targets.push({ key: draftMentionTargets.value.find(target => target.element === element)?.key ?? Symbol(), element, mention });
    }
    draftMentionTargets.value = targets;
    void instance.nextTick(() => { if (sender === instance) updateMentionQuery(); });
  });
  instance.bus.on("agentConversation", xSender.EventSet.EVENT_COMMON_TAG_CLICK, (tag: { type: string; id?: string }) => {
    if (tag.type === "Mention" && tag.id) draftMentionPreview.value?.preview(tag.id);
  });
  const editor = instance.chatElement.richText;
  const nextTick = instance.nextTick.bind(instance);
  instance.nextTick = callback => nextTick(() => { if (sender === instance && editor.isConnected) return typeof callback === "function" ? callback() : callback; });
  const chatEditor = instance.chatEditor as typeof instance.chatEditor & { insertNodes(nodes: AnyTagProps[][]): Promise<void> };
  const insertNodes = chatEditor.insertNodes.bind(chatEditor);
  chatEditor.insertNodes = async nodes => {
    // 异步粘贴和输入法回调在编辑器卸载后不再新建输入节点。
    if (sender !== instance || !editor.isConnected) return;
    // 剪贴板节点不可信，而编辑器把 Custom 的 html 直接赋给 innerHTML；消息框不使用 Custom，一律降为纯文本。
    await insertNodes(nodes.map(line => line.map((tag): AnyTagProps => {
      if (tag.type !== "Custom") return tag;
      const template = document.createElement("template");
      template.innerHTML = tag.html;
      return { type: "Write", text: template.content.textContent ?? "" };
    })));
  };
  editor.setAttribute("role", "textbox");
  editor.setAttribute("aria-label", translate("消息"));
  editor.setAttribute("aria-multiline", "true");
  element.addEventListener("paste", pasteAttachments, true);
  element.addEventListener("input", endHistoryBrowsing, true);
  window.addEventListener("dragend", resetAttachmentDrag, true);
  window.addEventListener("drop", resetAttachmentDrag, true);
  window.addEventListener("blur", resetAttachmentDrag);
  const updateCursor = (event: Event) => {
    if (event instanceof KeyboardEvent) {
      if (event.key === "Escape") return;
      if (historyIndex < 0 && ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
        suppressedMentionUntilEdit = false;
      }
    }
    updateMentionQuery();
  };
  editor.addEventListener("keyup", updateCursor);
  editor.addEventListener("compositionend", updateCursor);
  if (pendingDraft) {
    const draft = pendingDraft;
    pendingDraft = undefined;
    void resetWithoutMentionTrigger(instance, { chatNode: draft.model }, () => {
      hasDraft.value = Boolean(getDraftContent().trim());
    });
  }
  onCleanup(() => {
    stopCompositionGuard();
    cancelVoiceInput();
    draftMentionTargets.value = [];
    sender = undefined;
    senderResize = undefined;
    element.removeEventListener("paste", pasteAttachments, true);
    element.removeEventListener("input", endHistoryBrowsing, true);
    window.removeEventListener("dragend", resetAttachmentDrag, true);
    window.removeEventListener("drop", resetAttachmentDrag, true);
    window.removeEventListener("blur", resetAttachmentDrag);
    resetAttachmentDrag();
    editor.removeEventListener("keyup", updateCursor);
    editor.removeEventListener("compositionend", updateCursor);
    // ACT: XSender 1.4.6 的排队聚焦不会随 destroy 取消；保留回调所需字段，库修复后可恢复直接销毁。
    Object.assign(instance.chatEditor, { focusFirst: () => {}, focusLast: () => {}, focusMark: () => {}, cursorView: () => {} });
    for (const line of instance.chatEditor.NODES) for (const tag of line.children) {
      if (tag.type === "Write" || tag.type === "Input") tag.focus = () => {};
    }
    instance.bus.offKeyEvent("agentConversation");
    instance.bus.emit(xSender.EventSet.EVENT_COMMON_DESTROY);
  });
});


function getDraft() {
  return {
    prompt: getDraftContent(),
    attachments: draftAttachments.value,
    mentions: draftMentions.value,
    mentionedIds: sender?.getTagData().mention.map(mention => mention.id) ?? [],
  };
}

function snapshotDraft(): DraftSnapshot {
  return {
    model: sender ? readDraftModel(sender) : undefined,
    mentions: draftMentions.value.map(item => ({ ...item })),
    attachments: draftAttachments.value.map(item => ({ ...item })),
  };
}

function hasUserDraft(): boolean {
  const liveText = sender?.chatElement.richText.textContent?.replace(/[\ufeff\u200b]/g, "").trim();
  return Boolean(getDraftContent().trim() || liveText || draftAttachments.value.length || draftMentions.value.length);
}

async function restoreDraft(draft: DraftSnapshot, options: { focus?: boolean } = {}) {
  historyIndex = -1;
  const queued = pendingDraft;
  if (!sender) {
    if (queued) {
      draftMentions.value = [...draft.mentions.map(item => ({ ...item })), ...queued.mentions];
      draftAttachments.value = [...draft.attachments.map(item => ({ ...item })), ...queued.attachments];
      pendingDraft = {
        model: mergePromptLines(draft.model, queued.model ?? []),
        mentions: [...draftMentions.value],
        attachments: [...draftAttachments.value],
      };
      hasDraft.value = Boolean(modelHasContent(pendingDraft.model));
    } else {
      draftMentions.value = draft.mentions.map(item => ({ ...item }));
      draftAttachments.value = draft.attachments.map(item => ({ ...item }));
      pendingDraft = { ...draft };
    }
    return;
  }
  draftMentions.value = draft.mentions.map(item => ({ ...item }));
  draftAttachments.value = draft.attachments.map(item => ({ ...item }));
  const instance = sender;
  const task = resetWithoutMentionTrigger(instance, { chatNode: draft.model }, () => {
    hasDraft.value = Boolean(getDraftContent().trim());
    if (options.focus !== false && sender === instance) instance.focus("last");
  });
  restorePromise = task;
  try {
    await task;
  } finally {
    if (restorePromise === task) restorePromise = undefined;
  }
}

function modelHasContent(model: AnyTagProps[][] | undefined) {
  return Boolean(model?.some(line => line.some(tag => tag.type === "Write" || tag.type === "Input" ? tag.text?.trim() : true)));
}

async function clearDraft() {
  historyIndex = -1;
  draftAttachments.value = [];
  draftMentions.value = [];
  if (sender) await resetWithoutMentionTrigger(sender);
  hasDraft.value = false;
}

defineExpose({
  getDraft,
  snapshotDraft,
  hasUserDraft,
  draftOccupied: computed(() => hasDraft.value || Boolean(draftAttachments.value.length || draftMentions.value.length)),
  restoreDraft,
  clearDraft,
  fillPrompt,
  editMessage,
  cancelEdit,
  restoreEditingDraft,
  focus: () => {
    if (!locked.value && sender) {
      setEditorEnabled(sender, props.active && !locked.value);
      sender.chatElement.richText.focus({ preventScroll: true });
      sender.focus("last");
    }
  },
});
</script>

<style lang="scss">
.agentConversation {
  .messageInput {
    --chat-text: var(--uiTextPrimary);
    --chat-text-placeholder: var(--uiTextTertiary);
    --chat-rect-padding: 12px;
    --chat-mention-text: var(--uiBrand);
    position: relative;
    z-index: 3;
    isolation: isolate;
    flex-shrink: 0;
    margin: 0 12px 8px;
    border: 0;
    border-radius: var(--uiRadiusLg);
    background: var(--uiFillDefault);
    box-shadow: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    .composerPassThrough,
    .senderActionsShell,
    .senderActionsShell > .senderActionsInner {
      display: contents;
    }

    &.voiceActive {
      background: var(--uiBrandTint);

      .senderInput {
        min-height: 100px;
        touch-action: none;
        user-select: none;
      }

      .senderEditor { opacity: 0; }
    }

    .senderInput {
      position: relative;

      .voiceOverlay {
        position: absolute;
        inset: 0;
        z-index: 12;
        overflow: auto;
        padding: 12px;
        border-radius: var(--uiRadiusLg);
        background: var(--uiFillDefault);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontBody);
        line-height: 24px;
        white-space: pre-wrap;
        overflow-wrap: anywhere;
        pointer-events: none;

        .voiceFeedback {
          display: flex;
          align-items: center;
          gap: var(--uiSpace10);
          min-height: 24px;
          color: var(--uiBrand);

          .voiceWave {
            display: inline-flex;
            align-items: center;
            justify-content: center;
            gap: 3px;
            height: 24px;
            flex-shrink: 0;

            > span {
              width: 3px;
              height: 22px;
              border-radius: var(--uiRadiusFull);
              background: currentColor;
              transform-origin: center;
              transition: transform 70ms linear;
            }
          }
        }

        .voiceTranscript { color: var(--uiTextPrimary); }

        @media (prefers-reduced-motion: reduce) {
          .voiceFeedback .voiceWave > span { transition: none; }
        }
      }
    }

    .attachmentDropHint {
      position: absolute;
      inset: 0;
      z-index: 13;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace4);
      border-radius: inherit;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-weight: 500;
      pointer-events: none;

      > svg {
        color: var(--uiTextSecondary);
      }

      small {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        font-weight: 400;
      }
    }

    .senderResizeHandle {
      position: absolute;
      z-index: 12;
      top: -4px;
      right: 12px;
      left: 12px;
      height: 8px;
      border-radius: var(--uiRadiusFull);
      cursor: ns-resize;
      touch-action: none;
      user-select: none;

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTint);
      }
    }

    .draftAttachments {
      padding: 12px 12px 0;
    }

    .senderEditor .chat-placeholder-wrap {
      font-size: 13px;
      font-style: normal;
      line-height: 20px;
    }

    .editingBanner {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: 4px 12px;
      color: var(--uiTextSecondary);
      font-size: 12px;
    }

    .senderEditor .chat-tag-mention {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      min-height: 22px;
      padding: 0 6px;
      max-width: 100%;
      vertical-align: middle;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBrandTint);
      color: var(--uiBrand);
      font-size: 12px;
      font-weight: 500;
      white-space: normal;
      overflow-wrap: anywhere;
      cursor: pointer;

      .agentMentionThumbnail {
        display: inline-flex;
        flex-shrink: 0;

        .mentionThumbnail { width: 18px; height: 18px; border-radius: var(--uiRadiusSm); }
      }
      .agentMentionLabel { min-width: 0; }
    }

    .senderActions {
      display: flex;
      justify-content: flex-end;
      align-items: center;
      gap: 4px;
      padding: 4px 8px 8px;

      > .actionButton:not(.sendButton) {
        width: 28px;
        height: 28px;
        margin-left: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
      }

      .modelPopover {
        flex: 1;
        min-width: 0;
        max-width: 244px;
        margin-right: auto;
      }

      .contextButton {
        width: 24px;
        height: 24px;
        flex-shrink: 0;
        margin: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
      }

      .voiceButton {
        width: 28px;
        height: 28px;
        flex-shrink: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
        color: var(--uiTextSecondary);

        &.voiceActive {
          background-color: var(--uiBrandFill);
          color: var(--uiTextOnBrand);
        }
      }

      .tooltipTrigger {
        flex-shrink: 0;
      }

      .goalToggleButton {
        width: 28px;
        height: 28px;
        flex-shrink: 0;
        margin: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
        color: var(--uiTextSecondary);

        &.active {
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
        }
      }

      .sendButton {
        width: 32px;
        height: 32px;
        margin-left: var(--uiSpace12);
      }
    }

    // 单行时整条 48px，按钮与第一行垂直居中；内容变多时按钮留在底部。
    &.compact {
      --chat-rect-padding: 8px;

      // 占位符与输入的文字同样字号和行高，和两侧按钮对齐在同一条中线上。
      .senderEditor .chat-placeholder-wrap {
        font-size: 14px;
        line-height: 24px;
      }

      &:not(.mobileChat) { container: botComposer / inline-size; }

      .senderBody {
        display: flex;
        align-items: flex-end;
        gap: 4px;
        padding: 4px 8px;
      }

      .modelSlot {
        position: relative;
        // x-sender 内部 .chat-area-wrap 使用 z-index: 10，需在 .messageInput 的 isolation 上下文内压过输入区。
        z-index: 12;
        flex-shrink: 0;
        width: 32px;
        height: 32px;
        margin-bottom: 4px;

        // Linux 下收起态把实际盒宽严格限制在 32px 槽位内（内部按展开宽度排版），避免 WebKitGTK 下不可见裁切区截获输入区左侧点击。
        html[data-linux="1"] & .modelPopover.compact {
          overflow: hidden;
          transition:
            width var(--uiDurationBase) var(--uiEaseStandard),
            clip-path var(--uiDurationBase) var(--uiEaseStandard),
            background-color var(--uiDurationBase) var(--uiEaseStandard);

          &:not(:hover):not(:focus-within):not(.expanded) {
            width: 100%;
            clip-path: none;

            .modelSelectHost {
              flex: none;
              width: min(244px, calc(100vw - 64px));
            }
          }

          @media (prefers-reduced-motion: reduce) {
            transition: none;
          }
        }
      }

      .senderInput {
        flex: 1;
        min-width: 0;
      }

      .senderActions {
        flex-shrink: 0;
        margin-bottom: 4px;
        padding: 0;

        .sendButton { margin-left: 4px; }
      }
    }

    // 分屏、文档预览或窄窗下先保证编辑区可用，再让操作自然分行。
    @container botComposer (max-width: 510px) {
      &.compact:not(.mobileChat) {
        .senderBody { display: grid; grid-template-columns: auto minmax(0, 1fr); padding: var(--uiSpace8); }
        .senderInput { grid-column: 1 / -1; grid-row: 1; }
        .modelSlot { grid-column: 1; grid-row: 2; margin: 0; align-self: center; }
        .senderActions {
          grid-column: 2;
          grid-row: 2;
          flex-wrap: wrap;
          justify-content: flex-end;
          margin: 0;
          gap: var(--uiSpace2);
        }
      }
    }

    @media (min-width: 641px) and (pointer: coarse) {
      &.compact:not(.mobileChat) .senderActions .stopButton + .sendButton { margin-left: var(--uiSpace8); }
    }
    @media (max-width: 640px) {
      .senderResizeHandle { display: none; }
      .senderEditor .chat-rich-text, .senderEditor .chat-placeholder-wrap { font-size: 16px; }
      .senderActions {
        flex-wrap: wrap;
        gap: 4px;
        > .actionButton:not(.sendButton), .contextButton, .voiceButton, .goalToggleButton, .sendButton {
          width: 40px;
          height: 40px;
          flex-shrink: 0;
        }
        .modelPopover { flex-basis: 100%; max-width: none; }
      }
      &.compact {
        .senderBody { display: grid; grid-template-columns: 40px minmax(0, 1fr); gap: 4px; padding: 8px; }
        .senderInput { grid-column: 1 / -1; grid-row: 1; }
        .modelSlot { grid-column: 1; grid-row: 2; width: 40px; height: 40px; margin: 0; }
        .senderActions { grid-column: 2; grid-row: 2; margin: 0; }
      }
    }
    // 长按语音时浮岛缩成胶囊，弧光与声纹跟随同一音量。
    &.mobileChat.compact {
      --islandHeight: 56px;
      --capsuleWidth: 184px;
      margin: 0 var(--uiSpace16) var(--uiSpace12);
      border-radius: 0;
      background: transparent;
      box-shadow: none;

      .composerPassThrough { position: relative; }

      .draftAttachments {
        margin-bottom: var(--uiSpace8);
        padding: var(--uiSpace8) var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgElevated);
        box-shadow: none;
      }

      .senderBody {
        position: relative;
        isolation: isolate;
        display: flex;
        align-items: flex-end;
        gap: var(--uiSpace4);
        width: 100%;
        min-height: var(--islandHeight);
        box-sizing: border-box;
        margin-inline: auto;
        padding: var(--uiSpace8);
        border-radius: var(--uiRadiusXl);
        background: var(--uiBgElevated);
        box-shadow: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          transform 90ms linear,
          background-color var(--uiDurationBase) var(--uiEaseStandard);

        > .modelSlot, > .senderInput, > .senderActionsShell {
          transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
        }

        > .modelSlot {
          display: flex;
          flex-shrink: 0;
          align-items: center;
          justify-content: center;
          width: 40px;
          height: 40px;
          margin: 0;
        }

        // 浮岛只有一行高：占位提示不换行，放不下时省略。
        .senderEditor .chat-placeholder-wrap {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          word-break: normal;
        }
      }

      // 语音胶囊：浮岛收窄到固定宽度、单行高度，输入与按钮淡出，声纹淡入；音量越大胶囊越鼓、光越亮越高。
      &.voiceActive {
        .senderBody {
          width: var(--capsuleWidth);
          height: var(--islandHeight);
          min-height: 0;
          overflow: visible;
          transform: scale(calc(1 + var(--voiceLevel, 0) * 0.06));

          background: linear-gradient(var(--uiBrandTint), var(--uiBrandTint)), var(--uiBgElevated);
          > .modelSlot, > .senderInput, > .senderActionsShell {
            opacity: 0;
            pointer-events: none;
          }
          // 按压起点在编辑器上（触屏的隐式捕获仍指向它），只淡出不隐藏，免得打断这次按压。
          > .modelSlot, > .senderActionsShell { visibility: hidden; }
          > .senderInput { position: absolute; inset: 0; overflow: hidden; }
          > .modelSlot, > .senderActionsShell { position: absolute; }
        }
      }

      .voiceCapsule {
        position: absolute;
        inset: 0;
        z-index: 1;
        display: flex;
        align-items: center;
        justify-content: center;
        gap: 3px;
        pointer-events: none;
        animation: capsuleIn var(--uiDurationBase) var(--uiEaseStandard) both;

        > span {
          width: 3px;
          height: 26px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrand);
          transform-origin: 50% 50%;
          transition: transform 80ms linear;
        }
      }

      // 胶囊上方的识别文字与提示，左右两侧是取消 / 转文字目标区。
      .voiceStage {
        position: absolute;
        right: 0;
        bottom: 0;
        left: 0;
        height: var(--islandHeight);
        pointer-events: none;

        .voiceBubble {
          position: absolute;
          right: 0;
          bottom: calc(100% + var(--uiSpace16));
          left: 0;
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          padding: var(--uiSpace12) var(--uiSpace16);
          border-radius: var(--uiRadiusMd);
          background: var(--uiBgElevated);
          animation: capsuleIn var(--uiDurationBase) var(--uiEaseStandard) both;

          small {
            color: var(--uiTextTertiary);
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
          }

          p {
            display: flex;
            justify-content: flex-end;
            margin: 0;
            overflow: hidden;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBody);
            line-height: var(--uiLineBody);
            white-space: nowrap;

            > span { flex-shrink: 0; }
          }
        }

        .voiceTarget {
          position: absolute;
          top: 50%;
          display: flex;
          flex-direction: column;
          align-items: center;
          gap: var(--uiSpace4);
          color: var(--uiTextSecondary);
          translate: 0 -22px;
          transition: color var(--uiDurationFast) var(--uiEaseStandard);
          animation: capsuleIn var(--uiDurationBase) var(--uiEaseStandard) both;

          svg {
            box-sizing: content-box;
            padding: 12px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
          }

          small { font-size: var(--uiFontCaption); line-height: 16px; }

          &.isArmed {
            color: var(--uiTextPrimary);

            svg {
              background: var(--uiInkFill);
              color: var(--uiTextOnInk);
              transform: scale(1.15);
            }
          }
        }

        .cancelTarget { left: var(--uiSpace4); }
        .textTarget { right: var(--uiSpace4); }

        &.intent-cancel .voiceBubble p { color: var(--uiTextTertiary); }
      }

      .senderInput { flex: 1; min-width: 0; align-self: center; }
      .senderActions {
        flex-wrap: nowrap;
        align-items: center;
        gap: var(--uiSpace4);
        margin: 0;
        padding: 0;

        .contextButton {
          width: 40px;
          height: 40px;
        }
      }
      .senderActions > .actionButton {
        width: 40px;
        height: 40px;
        margin: 0;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
      }
      // 只缩放图标；紧凑输入栏的按钮在按住时仍有完整的触控区。
      .senderActions > .actionButton {
        > svg { transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
        &:active:not(:disabled) > svg { transform: scale(0.92); transition-duration: var(--uiDurationInstant); }
      }
      .senderEditor .chat-placeholder-wrap { font-size: 16px; }
      // 按住说话时编辑器不选字、不弹系统菜单。
      &.voiceActive .senderEditor { -webkit-user-select: none; user-select: none; -webkit-touch-callout: none; }

      @media (prefers-reduced-motion: reduce) {
        .senderBody, .voiceCapsule > span { transition: none; }
        &.voiceActive .senderBody { transform: none; }
        .voiceCapsule, .voiceStage .voiceBubble, .voiceStage .voiceTarget { animation: none; }
      }
    }
  }
}

@keyframes capsuleIn {
  from { opacity: 0; }
  to { opacity: 1; }
}
</style>
