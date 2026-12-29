<template>
  <div class="composerDock">
    <!-- 圆桌席位配置浮卡（圆桌模式且未收起、非流式时展示） -->
    <transition name="sciPanel">
      <seatConfigBar
        v-if="mode === 'roundtable' && roundtableConfigOpen && !streaming"
        v-model:seats="roundtableSeats"
        v-model:moderator="roundtableModerator"
        v-model:openingMode="openingMode"
        v-model:enablePeerReview="enablePeerReview"
        v-model:enableSynthesis="enableSynthesis"
        v-model:maxIterations="maxIterations"
        v-model:stopOnConsensus="stopOnConsensus"
        v-model:workflowInstructions="workflowInstructions"
        v-model:presetLabel="roundtablePresetLabel"
        v-model:appliedPresetId="roundtablePresetId"
        v-model:appliedSignature="roundtablePresetSignature"
        :disabled="streaming"
        @collapse="roundtableConfigOpen = false" />
    </transition>

    <!-- 对话思考/加载/工具/流式动画状态条或收束后 @席位续答提示条（位于输入框正上方） -->
    <transition name="sciPanel" mode="out-in">
      <div v-if="statusActive && $slots.status" key="status" class="statusBannerSlot">
        <slot name="status" />
      </div>

      <div v-else-if="detectedTargetSeat" key="followUp" class="followUpBanner" role="status">
        <icon-at :size="14" aria-hidden="true" />
        <span>将仅唤醒「{{ detectedTargetSeat.roleName }}」针对最近圆桌单独续答</span>
      </div>
    </transition>

    <div ref="inputShellRef" class="inputShell">
      <component :is="glowField" v-if="glowField" :on="true" :live="streaming" />
      <transition name="sciPopover">
        <div v-if="mentionMenuOpen && filteredMentionSeats.length" class="mentionAutocomplete" role="listbox" aria-label="选择要 @ 的圆桌席位">
          <button
            v-for="(seat, idx) in filteredMentionSeats"
            :key="seat.seatId"
            type="button"
            class="mentionCandidate"
            :class="{ active: idx === mentionHighlightIndex }"
            role="option"
            :aria-selected="idx === mentionHighlightIndex"
            @mouseenter="mentionHighlightIndex = idx"
            @mousedown.prevent="applyMentionCandidate(seat.roleName)">
            <span class="mentionRole">@{{ seat.roleName }}</span>
            <span class="mentionModel">{{ modelNamer(seat.modelId).text }}</span>
          </button>
        </div>
      </transition>

      <transition name="sciPanel">
        <div v-if="attachedQuotes.length" class="quotesTray" aria-label="已附带引用列表">
          <div v-if="attachedQuotes.length > 1" class="quotesTrayHeader">
            <span class="trayCount tabularNums">
              已引用 {{ attachedQuotes.length }} 条 · {{ commentedQuoteCount }}/{{ attachedQuotes.length }} 已填回复
            </span>
            <button type="button" class="trayClearBtn" @click="attachedQuotes = []">清空</button>
          </div>

          <transition-group name="sciListItem" tag="div" class="quotesTrayList">
            <div v-for="(q, idx) in attachedQuotes" :key="q.id || idx" class="quoteChip">
              <div class="quoteChipTop">
                <icon-quote v-if="attachedQuotes.length === 1" :size="14" class="quoteChipIcon" aria-hidden="true" />
                <span v-else class="quoteIndexBadge tabularNums">#{{ idx + 1 }}</span>
                <span class="quoteChipSource">
                  {{ quoteSourceLabel(q) }}{{ q.truncated ? `（已截取前 ${maxQuoteChars} 字）` : "" }}
                </span>
                <button
                  type="button"
                  class="quoteChipRemove"
                  :aria-label="`移除第 ${idx + 1} 条引用`"
                  title="移除此引用"
                  @click="removeQuote(idx)">
                  <icon-x :size="13" aria-hidden="true" />
                </button>
              </div>
              <span class="quoteChipText">{{ q.text }}</span>
              <div class="quoteCommentRow">
                <icon-corner-down-right :size="13" class="quoteCommentIcon" aria-hidden="true" />
                <textarea
                  :ref="el => setQuoteCommentInputRef(q.id, el)"
                  :value="q.comment ?? ''"
                  rows="1"
                  class="quoteCommentInput"
                  :placeholder="attachedQuotes.length > 1 ? `针对引用 #${idx + 1} 的回复…` : '针对此引用的回复…（Enter 发送，Shift+Enter 换行）'"
                  :aria-label="`引用 #${idx + 1} 的对应回复`"
                  @input="onQuoteCommentInput(idx, $event)"
                  @keydown="onQuoteCommentKeydown($event)" />
              </div>
            </div>
          </transition-group>
        </div>
      </transition>

      <textarea
        ref="textareaRef"
        v-model="draft"
        class="composerTextarea"
        rows="2"
        :placeholder="inputPlaceholder"
        aria-label="学术研讨消息输入框"
        @focus="wakeKernel"
        @input="onTextInput"
        @keydown="onTextareaKeydown" />

      <div ref="composerBottomRef" class="composerBottomActions">
        <div class="composerControls">
          <div class="modeSegmented" role="tablist" aria-label="研讨模式切换">
            <span class="modeSlider" :class="{ roundtable: mode === 'roundtable' }" aria-hidden="true" />
            <button
              type="button"
              class="modeTabBtn"
              role="tab"
              :aria-selected="mode === 'single'"
              :disabled="streaming"
              @click="mode = 'single'">
              单聊
            </button>
            <button
              type="button"
              class="modeTabBtn"
              role="tab"
              :aria-selected="mode === 'roundtable'"
              :disabled="streaming"
              @click="mode = 'roundtable'">
              圆桌
            </button>
          </div>

          <template v-if="mode === 'single'">
            <kernelSwitcher
              class="kernelSlot"
              :families="chat.families"
              :vendor="chat.vendor ?? ''"
              :options="chat.options"
              :router="chat.router"
              :signedIn="chat.signedIn"
              :modelLabel="lastModelLabel"
              :ready="chat.state === 'ready'"
              :loading="chat.busy"
              :disabled="streaming"
              :compact="compactKernel"
              @open="chat.refresh()"
              @pickKernel="chat.choose($event)"
              @pickModel="chat.pickModel($event)"
              @login="chat.showLogin()"
              @openSettings="emit('openSettings', $event)" />
            <select v-if="chat.nativeMode" class="accessBtn" aria-label="内核权限"
              :value="chat.nativeMode.currentValue" :disabled="streaming || chat.busy" @change="selectNativeMode">
              <option v-for="item in chat.nativeMode.options" :key="item.value" :value="item.value">{{ item.name }}</option>
            </select>
            <button
              v-if="chat.vendor"
              type="button"
              class="accessBtn"
              :class="{ full: chat.full }"
              :aria-pressed="chat.full"
              :aria-label="chat.full ? 'Coda 工具授权：完全访问' : 'Coda 工具授权：智能允许'"
              :title="chat.full ? 'Coda 工具授权：完全访问，点击切回智能允许' : 'Coda 工具授权：智能允许，点击切换完全访问'"
              :disabled="streaming"
              @click="chat.toggleFull()">
              <component :is="chat.full ? IconShieldOff : IconShieldCheck" :size="15" aria-hidden="true" />
              <span v-if="!compactKernel">Coda 工具 · {{ chat.full ? "完全访问" : "智能允许" }}</span>
            </button>
          </template>

          <button
            v-else
            type="button"
            class="roundtableTriggerBtn"
            :class="{ open: roundtableConfigOpen, warn: roundtableNotice }"
            :disabled="streaming"
            :aria-expanded="roundtableConfigOpen"
            :title="roundtableNotice || '展开或收起圆桌席位配置'"
            @click="roundtableConfigOpen = !roundtableConfigOpen">
            <span class="triggerDots" aria-hidden="true">
              <span
                v-for="(seat, idx) in roundtableSeats"
                :key="seat.seatId"
                class="triggerDot"
                :style="{ background: `var(--uiNode${roundtableSeatColorIndex(idx)}Mid)` }" />
            </span>
            <span class="triggerLabel">{{ roundtablePresetLabel }}</span>
            <span class="triggerCount tabularNums">{{ roundtableTriggerSummary }}</span>
            <icon-alert-triangle v-if="roundtableNotice" :size="12" class="triggerWarnIcon" aria-hidden="true" />
            <icon-chevron-down :size="13" class="triggerChevron" :class="{ open: roundtableConfigOpen }" aria-hidden="true" />
          </button>

          <span
            v-if="pinnedCount > 0"
            class="pinnedNotice"
            :title="`已附带 ${pinnedCount} 份参考`"
            :aria-label="`已附带 ${pinnedCount} 份参考`">
            <icon-pin :size="12" aria-hidden="true" />
            <span class="pinnedText">已附带 </span>
            <span class="tabularNums">{{ pinnedCount }}</span>
            <span class="pinnedText"> 份参考</span>
          </span>
        </div>

        <div class="sendButtons">
          <kernelEffort
            v-if="mode === 'single' && chat.effort"
            :option="chat.effort"
            :disabled="streaming || chat.state === 'opening'"
            @commit="chat.setEffort($event)" />

          <actionButton
            v-if="streaming"
            variant="danger"
            size="small"
            compactTouch
            aria-label="停止生成"
            :disabled="stopping"
            @click="emit('stop')">
            <icon-player-stop-filled :size="13" aria-hidden="true" />
            <span>停止</span>
          </actionButton>

          <actionButton
            v-if="!streaming || canSteer"
            :variant="submitVariant"
            size="small"
            compactTouch
            :disabled="!canSend"
            :title="mode === 'roundtable' && !streaming ? roundtableBlock || undefined : undefined"
            @click="submit">
            <icon-arrow-up :size="14" aria-hidden="true" />
            <span>{{ streaming ? "插话" : detectedTargetSeat ? "续答" : mode === "roundtable" ? "发起圆桌" : "发送" }}</span>
          </actionButton>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, type ComponentPublicInstance } from "vue";
import { createModelNamer, isModelOffline } from "@coda/contracts/modelCatalog";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconAt,
  IconChevronDown,
  IconCornerDownRight,
  IconPin,
  IconPlayerStopFilled,
  IconQuote,
  IconShieldCheck,
  IconShieldOff,
  IconX,
} from "@tabler/icons-vue";
import type { RoundtableModeratorConfig, RoundtableOpeningMode, RoundtableSeatConfig } from "../../api";
import {
  buildQuotedPrompt,
  maxAttachedQuotes,
  maxQuoteChars,
  quoteDedupKey,
  quoteSourceLabel,
  type ScienceQuote,
} from "../../quote";
import { useScienceHost, type ScienceModelOption } from "../../host";
import {
  hasRepeatedModels,
  loadCustomRoundtablePresets,
  loadLastRoundtablePresetId,
  pickDistinctModelsForPreset,
  resolveCustomRoundtablePreset,
  roundtableConfigSignature,
  roundtablePresets,
  roundtableSeatColorIndex,
  visibleBuiltInRoundtablePresets,
} from "../../presets";
import type { ChatKernel } from "./chatKernel";
import seatConfigBar from "./seatConfigBar.vue";

const {
  availableModels,
  defaultModelId,
  defaultThinkingLevel,
  toast,
  components: { actionButton, glowField, kernelEffort, kernelSwitcher },
} = useScienceHost();

const props = defineProps<{
  streaming: boolean;
  /** 已经点了停止，等电脑收尾。 */
  stopping?: boolean;
  /** 圆桌还在进行，可以中途插话。单聊要等这一轮结束。 */
  canSteer?: boolean;
  /** 单聊用的内核。 */
  chat: ChatKernel;
  /** 上一条单聊回复用的模型，内核还没启动时先显示它。 */
  lastModelLabel?: string;
  statusActive?: boolean;
  pinnedCount: number;
  lastRoundtableSeats?: readonly { seatId: string; roleName: string; modelId: string }[];
  canFollowUpLastRound?: boolean;
}>();

const emit = defineEmits<{
  /** `restore` 把原文放回输入框，内核没收下时调用。 */
  sendSingle: [payload: { prompt: string; quotes?: ScienceQuote[]; restore: () => void }];
  sendRoundtable: [payload: {
    prompt: string;
    quotes?: ScienceQuote[];
    seats: RoundtableSeatConfig[];
    moderator: RoundtableModeratorConfig;
    openingMode: RoundtableOpeningMode;
    enablePeerReview: boolean;
    enableSynthesis: boolean;
    maxIterations: number;
    stopOnConsensus: boolean;
    workflowInstructions?: string;
  }];
  steer: [payload: { content: string; quotes?: ScienceQuote[]; targetSeatId?: string; targetSeatName?: string; restore: () => void }];
  followUp: [payload: { prompt: string; quotes?: ScienceQuote[]; targetSeatId: string; targetSeatName: string }];
  stop: [];
  openSettings: [panel: string];
}>();

function selectNativeMode(event: Event) {
  const select = event.target as HTMLSelectElement;
  const selected = select.value;
  select.value = props.chat.nativeMode?.currentValue ?? "";
  void props.chat.setNativeMode(selected);
}

const mode = defineModel<"single" | "roundtable">("mode", { default: "single" });
const draft = ref("");
const attachedQuotes = ref<ScienceQuote[]>([]);
const quoteCommentInputs = new Map<string, HTMLTextAreaElement>();
const commentedQuoteCount = computed(() => attachedQuotes.value.filter(q => Boolean(q.comment?.trim())).length);
const hasQuoteComment = computed(() => attachedQuotes.value.some(q => Boolean(q.comment?.trim())));
const inputShellRef = ref<HTMLElement>();
const composerBottomRef = ref<HTMLElement>();
const composerBottomWidth = ref(0);
let composerBottomObserver: ResizeObserver | undefined;
const textareaRef = ref<HTMLTextAreaElement>();

const customRoundtableLabel = "自定义圆桌";

function resolveDefaultRoundtablePreset(
  models: readonly ScienceModelOption[],
  defId?: string,
  defThinking?: string,
  preferredId?: string,
) {
  const visibleBuiltIns = visibleBuiltInRoundtablePresets();
  const customList = loadCustomRoundtablePresets();
  const targetId = (preferredId ?? loadLastRoundtablePresetId()).trim();

  const wrapResolved = (
    id: string,
    label: string,
    resolved: {
      seats: RoundtableSeatConfig[];
      moderator: RoundtableModeratorConfig;
      openingMode: RoundtableOpeningMode;
      enablePeerReview: boolean;
      enableSynthesis: boolean;
      maxIterations: number;
      stopOnConsensus: boolean;
      workflowInstructions: string;
    },
    withSignature = true,
  ) => ({
    id,
    label,
    seats: resolved.seats,
    moderator: resolved.moderator,
    openingMode: resolved.openingMode,
    enablePeerReview: resolved.enablePeerReview,
    enableSynthesis: resolved.enableSynthesis,
    maxIterations: resolved.maxIterations,
    stopOnConsensus: resolved.stopOnConsensus,
    workflowInstructions: resolved.workflowInstructions,
    signature: withSignature
      ? roundtableConfigSignature(resolved.seats, resolved.moderator, {
        openingMode: resolved.openingMode,
        enablePeerReview: resolved.enablePeerReview,
        enableSynthesis: resolved.enableSynthesis,
        maxIterations: resolved.maxIterations,
        stopOnConsensus: resolved.stopOnConsensus,
        workflowInstructions: resolved.workflowInstructions,
      })
      : "",
  });

  if (targetId) {
    const matchedBuiltIn = visibleBuiltIns.find(item => item.id === targetId);
    if (matchedBuiltIn) {
      return wrapResolved(
        matchedBuiltIn.id,
        matchedBuiltIn.label,
        pickDistinctModelsForPreset(matchedBuiltIn, models, defId, defThinking),
      );
    }
    const matchedCustom = customList.find(item => item.id === targetId);
    if (matchedCustom) {
      return wrapResolved(
        matchedCustom.id,
        matchedCustom.label,
        resolveCustomRoundtablePreset(matchedCustom, models, defId, defThinking),
      );
    }
  }

  const firstBuiltIn = visibleBuiltIns[0];
  if (firstBuiltIn) {
    return wrapResolved(
      firstBuiltIn.id,
      firstBuiltIn.label,
      pickDistinctModelsForPreset(firstBuiltIn, models, defId, defThinking),
    );
  }
  const firstCustom = customList[0];
  if (firstCustom) {
    return wrapResolved(
      firstCustom.id,
      firstCustom.label,
      resolveCustomRoundtablePreset(firstCustom, models, defId, defThinking),
    );
  }
  return wrapResolved(
    "",
    customRoundtableLabel,
    pickDistinctModelsForPreset(roundtablePresets[0]!, models, defId, defThinking),
    false,
  );
}

const initialPreset = resolveDefaultRoundtablePreset(
  availableModels.value,
  defaultModelId.value,
  defaultThinkingLevel.value,
);
const roundtableSeats = ref<RoundtableSeatConfig[]>(initialPreset.seats);
const roundtableModerator = ref<RoundtableModeratorConfig>(initialPreset.moderator);
const openingMode = ref<RoundtableOpeningMode>(initialPreset.openingMode);
const enablePeerReview = ref<boolean>(initialPreset.enablePeerReview);
const enableSynthesis = ref<boolean>(initialPreset.enableSynthesis);
const maxIterations = ref<number>(initialPreset.maxIterations);
const stopOnConsensus = ref<boolean>(initialPreset.stopOnConsensus);
const workflowInstructions = ref<string>(initialPreset.workflowInstructions);
const roundtableConfigOpen = ref(true);
const roundtablePresetId = ref(initialPreset.id);
const roundtablePresetLabel = ref(initialPreset.label);
const roundtablePresetSignature = ref(initialPreset.signature);
// 圆桌要用的模型：各席位，加上要综合时的主持。
const roundtableModelIds = computed(() => [
  ...roundtableSeats.value.map(seat => seat.modelId),
  ...(enableSynthesis.value ? [roundtableModerator.value.modelId] : []),
]);
/** 模型用不了的那一席，都能用时为空。 */
const brokenSeat = computed(() => {
  const gone = (modelId: string) => availableModels.value.length > 0 && isModelOffline(modelId, availableModels.value);
  const seat = roundtableSeats.value.find(item => gone(item.modelId));
  if (seat) return seat.roleName.trim() || "未命名席位";
  return enableSynthesis.value && gone(roundtableModerator.value.modelId) ? "主持" : "";
});
/** 圆桌现在为什么不能发起，能发起时为空。 */
const roundtableBlock = computed(() => {
  if (roundtableSeats.value.length < 2) return "请先配置至少 2 个圆桌席位";
  if (!roundtableModelIds.value.every(Boolean)) return "请先给席位和主持选好模型";
  return brokenSeat.value ? `「${brokenSeat.value}」的模型用不了，重选后才能发起圆桌` : "";
});
const roundtableNotice = computed(() => {
  if (brokenSeat.value) return roundtableBlock.value;
  return hasRepeatedModels(roundtableSeats.value.map(seat => seat.modelId), availableModels.value) ? "存在重复模型，点击展开调整圆桌席位" : "";
});
const roundtableTriggerSummary = computed(() => {
  const parts: string[] = [`${roundtableSeats.value.length}席`];
  if (maxIterations.value > 1) parts.push(`最多${maxIterations.value}轮`);
  if (openingMode.value === "sequential") parts.push("接力");
  if (!enableSynthesis.value) parts.push("无综合");
  return parts.join(" · ");
});

const mentionMenuOpen = ref(false);
const mentionQuery = ref("");
const mentionHighlightIndex = ref(0);

const modelNamer = computed(() => createModelNamer(availableModels.value));
// 窄宽时内核胶囊只留标志，保证底栏单行排布（与 Harness 一致）。
const compactKernel = computed(() => {
  if (composerBottomWidth.value <= 0) return false;
  const threshold = 374
    + (props.chat.effort ? 92 : 0)
    + (props.chat.nativeMode ? 200 : 90)
    + (props.pinnedCount > 0 ? 92 : 0);
  return composerBottomWidth.value < threshold;
});

// 开始输入才启动内核，翻看旧研讨时不占用。
function wakeKernel() {
  if (mode.value === "single") void props.chat.open();
}

// 目录比页面晚到时，先前配出来的席位只有默认模型，到了再按预设配一次。之后席位归用户，模型下线只提示，不整套重来。
let presetSeeded = availableModels.value.length > 0;
watch(
  [availableModels, defaultModelId, defaultThinkingLevel],
  ([models, defId, defThinking]) => {
    if (!presetSeeded && models.length) {
      presetSeeded = true;
      const nextPreset = resolveDefaultRoundtablePreset(
        models,
        defId,
        defThinking,
        roundtablePresetId.value || loadLastRoundtablePresetId(),
      );
      roundtableSeats.value = nextPreset.seats;
      roundtableModerator.value = nextPreset.moderator;
      openingMode.value = nextPreset.openingMode;
      enablePeerReview.value = nextPreset.enablePeerReview;
      enableSynthesis.value = nextPreset.enableSynthesis;
      maxIterations.value = nextPreset.maxIterations;
      stopOnConsensus.value = nextPreset.stopOnConsensus;
      workflowInstructions.value = nextPreset.workflowInstructions;
      roundtablePresetId.value = nextPreset.id;
      roundtablePresetLabel.value = nextPreset.label;
      roundtablePresetSignature.value = nextPreset.signature;
    }
  },
  { immediate: true },
);

onMounted(() => {
  const el = composerBottomRef.value;
  if (!el) return;
  if (el.offsetWidth > 0) composerBottomWidth.value = el.offsetWidth;
  if (typeof ResizeObserver !== "undefined") {
    composerBottomObserver = new ResizeObserver(entries => {
      const width = Math.round(entries[0]?.contentRect.width ?? el.offsetWidth);
      if (width > 0) composerBottomWidth.value = width;
    });
    composerBottomObserver.observe(el);
  }
});

onBeforeUnmount(() => {
  composerBottomObserver?.disconnect();
  composerBottomObserver = undefined;
});

const activeMentionSeats = computed(() => {
  if (props.lastRoundtableSeats?.length && (props.streaming || props.canFollowUpLastRound)) {
    return props.lastRoundtableSeats;
  }
  return roundtableSeats.value;
});

const filteredMentionSeats = computed(() => {
  const q = mentionQuery.value.trim().toLowerCase();
  return activeMentionSeats.value.filter(seat => !q || seat.roleName.toLowerCase().includes(q));
});

const detectedTargetSeat = computed(() => {
  if (props.streaming || !props.canFollowUpLastRound || !props.lastRoundtableSeats?.length) return null;
  const match = /^[@＠](\S+)/.exec(draft.value.trimStart());
  if (!match) return null;
  const name = match[1]!;
  return props.lastRoundtableSeats.find(s => s.roleName === name) ?? null;
});

const inputPlaceholder = computed(() => {
  if (attachedQuotes.value.length) {
    return props.canSteer || mode.value === "roundtable" || props.canFollowUpLastRound
      ? "可选：补充对以上引用的整体说明或 @席位名…（各条引用均可在上方继续编辑）"
      : "可选：补充对以上引用的整体说明…（各条引用均可在上方继续编辑）";
  }
  if (props.canSteer) return "输入追加条件（全局插话），或 @席位名 定向插话… (Enter 发送)";
  if (props.streaming) return "可以先写好下一条，这轮结束后发送";
  if (mode.value === "roundtable") {
    if (brokenSeat.value) return roundtableBlock.value;
    return "输入研究问题发起 2–4 席位异构圆桌；收束后可输入 @席位名 定向追问… (Enter 发送，Shift+Enter 换行)";
  }
  return "输入学术问题、文献研读或绘图分析需求… (Enter 发送，Shift+Enter 换行)";
});

const roundtableReady = computed(() => !roundtableBlock.value);

// 内核还没启动也能发，发送时会先把它打开。
const singleReady = computed(() =>
  Boolean(props.chat.vendor) && ["idle", "opening", "ready"].includes(props.chat.state),
);

const canSend = computed(() => {
  const hasContent = Boolean(draft.value.trim()) || hasQuoteComment.value;
  if (!hasContent) return false;
  if (props.streaming) return Boolean(props.canSteer);
  if (detectedTargetSeat.value) return true;
  if (mode.value === "single") return singleReady.value;
  return roundtableReady.value;
});

const submitVariant = computed<"ink" | "brand">(() =>
  !props.streaming && !detectedTargetSeat.value && mode.value === "roundtable" ? "brand" : "ink",
);

function detectInlineTargetSeat(text: string) {
  const match = /^[@＠](\S+)/.exec(text.trimStart());
  if (!match) return undefined;
  const name = match[1]!;
  return activeMentionSeats.value.find(s => s.roleName === name);
}

function updateMentionState() {
  const el = textareaRef.value;
  if (!el) {
    mentionMenuOpen.value = false;
    return;
  }
  const cursor = el.selectionStart ?? draft.value.length;
  const before = draft.value.slice(0, cursor);
  const match = /(?:^|\s)[@＠]([^\s@＠]*)$/.exec(before);
  if (match && (mode.value === "roundtable" || props.canFollowUpLastRound)) {
    mentionQuery.value = match[1] ?? "";
    mentionMenuOpen.value = true;
    mentionHighlightIndex.value = 0;
  } else {
    mentionMenuOpen.value = false;
  }
}

function onTextInput() {
  updateMentionState();
}

function applyMentionCandidate(roleName: string) {
  const el = textareaRef.value;
  const cursor = el?.selectionStart ?? draft.value.length;
  const before = draft.value.slice(0, cursor);
  const after = draft.value.slice(cursor);
  const replaced = before.replace(/([@＠])([^\s@＠]*)$/, `@${roleName} `);
  draft.value = `${replaced}${after}`;
  mentionMenuOpen.value = false;
  void nextTick(() => {
    if (!el) return;
    el.focus();
    el.setSelectionRange(replaced.length, replaced.length);
  });
}

function insertSeatMention(roleName: string) {
  const prefix = `@${roleName} `;
  const cleaned = draft.value.replace(/^[@＠]\S*\s*/, "");
  draft.value = `${prefix}${cleaned}`;
  mentionMenuOpen.value = false;
  void nextTick(() => textareaRef.value?.focus());
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

function onTextareaKeydown(event: KeyboardEvent) {
  if (event.isComposing || (isLinux && event.keyCode === 229)) return;
  if (mentionMenuOpen.value && filteredMentionSeats.value.length) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      mentionHighlightIndex.value = (mentionHighlightIndex.value + 1) % filteredMentionSeats.value.length;
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      mentionHighlightIndex.value = (mentionHighlightIndex.value - 1 + filteredMentionSeats.value.length) % filteredMentionSeats.value.length;
      return;
    }
    if (event.key === "Enter" || event.key === "Tab") {
      event.preventDefault();
      const picked = filteredMentionSeats.value[mentionHighlightIndex.value];
      if (picked) applyMentionCandidate(picked.roleName);
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      mentionMenuOpen.value = false;
      return;
    }
  }
  if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    submit();
  }
}

function setQuoteCommentInputRef(quoteId: string | undefined, el: Element | ComponentPublicInstance | null) {
  if (!quoteId) return;
  if (el instanceof HTMLTextAreaElement) {
    quoteCommentInputs.set(quoteId, el);
    resizeQuoteCommentInput(el);
  } else {
    quoteCommentInputs.delete(quoteId);
  }
}

function resizeQuoteCommentInput(el: HTMLTextAreaElement) {
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 84)}px`;
}

function onQuoteCommentInput(idx: number, event: Event) {
  const target = event.target as HTMLTextAreaElement | null;
  if (!target) return;
  const current = attachedQuotes.value[idx];
  if (!current) return;
  current.comment = target.value;
  resizeQuoteCommentInput(target);
}

function onQuoteCommentKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    submit();
  }
}

watch(
  () => attachedQuotes.value.map(item => `${item.id ?? ""}\0${item.comment ?? ""}`),
  () => {
    void nextTick(() => {
      for (const el of quoteCommentInputs.values()) resizeQuoteCommentInput(el);
    });
  },
);

function focusQuoteComment(quoteId?: string) {
  void nextTick(() => {
    if (quoteId) {
      const el = quoteCommentInputs.get(quoteId);
      if (el) {
        resizeQuoteCommentInput(el);
        el.focus();
        el.setSelectionRange(el.value.length, el.value.length);
        return;
      }
    }
    const el = textareaRef.value;
    if (!el) return;
    el.focus();
    el.setSelectionRange(draft.value.length, draft.value.length);
  });
}

function removeQuote(idx: number) {
  const targetId = attachedQuotes.value[idx]?.id;
  if (targetId) quoteCommentInputs.delete(targetId);
  attachedQuotes.value = attachedQuotes.value.filter((_, i) => i !== idx);
}

// 没发出去的内容放回输入框，排在期间新写的内容前面。
function putBack(text: string, quotes: readonly ScienceQuote[] = []) {
  draft.value = [text, draft.value].filter(part => part.trim()).join("\n\n");
  attachedQuotes.value = [...quotes, ...attachedQuotes.value];
}

function keepDraft() {
  const text = draft.value;
  const quotes = attachedQuotes.value;
  return () => putBack(text, quotes);
}

function submit() {
  if (!canSend.value) {
    if (draft.value.trim() && !props.streaming && mode.value === "roundtable") toast.warning(roundtableBlock.value);
    return;
  }
  const prompt = draft.value.trim();
  const quotes = attachedQuotes.value.map(item => ({
    ...item,
    comment: item.comment?.trim() || undefined,
  }));
  // 清空草稿前先取续答目标：detectedTargetSeat 依赖草稿，清空后会变成 null。
  const followUpTarget = detectedTargetSeat.value;
  const restore = keepDraft();
  draft.value = "";
  attachedQuotes.value = [];
  quoteCommentInputs.clear();
  mentionMenuOpen.value = false;

  if (props.streaming) {
    const target = detectInlineTargetSeat(prompt);
    const stripped = target ? prompt.replace(/^[@＠]\S+\s*/, "").trim() : prompt;
    let overallPrompt = prompt;
    if (quotes.length === 1 && !quotes[0]!.comment && stripped) {
      quotes[0]!.comment = stripped;
      overallPrompt = "";
    }
    const boundQuotes = quotes.length ? quotes : undefined;
    emit("steer", {
      content: buildQuotedPrompt(overallPrompt, quotes),
      quotes: boundQuotes,
      targetSeatId: target?.seatId,
      targetSeatName: target?.roleName,
      restore,
    });
    return;
  }

  if (followUpTarget) {
    const stripped = prompt.replace(/^[@＠]\S+\s*/, "").trim();
    let overallPrompt = stripped;
    if (quotes.length === 1 && !quotes[0]!.comment && stripped) {
      quotes[0]!.comment = stripped;
      overallPrompt = "";
    }
    const boundQuotes = quotes.length ? quotes : undefined;
    emit("followUp", {
      prompt: buildQuotedPrompt(overallPrompt, quotes),
      quotes: boundQuotes,
      targetSeatId: followUpTarget.seatId,
      targetSeatName: followUpTarget.roleName,
    });
    return;
  }

  let overallPrompt = prompt;
  if (quotes.length === 1 && !quotes[0]!.comment && prompt) {
    quotes[0]!.comment = prompt;
    overallPrompt = "";
  }
  const boundQuotes = quotes.length ? quotes : undefined;

  if (mode.value === "single") {
    emit("sendSingle", { prompt: buildQuotedPrompt(overallPrompt, quotes), quotes: boundQuotes, restore });
    return;
  }

  emit("sendRoundtable", {
    prompt: buildQuotedPrompt(overallPrompt, quotes),
    quotes: boundQuotes,
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    openingMode: openingMode.value,
    enablePeerReview: enablePeerReview.value,
    enableSynthesis: enableSynthesis.value,
    maxIterations: maxIterations.value,
    stopOnConsensus: stopOnConsensus.value,
    workflowInstructions: workflowInstructions.value.trim() || undefined,
  });
}

function attachQuote(quote: ScienceQuote, prefill?: string, options?: { focus?: boolean }): "added" | "updated" | "duplicate" | "limit" {
  const key = quoteDedupKey(quote);
  const incomingComment = quote.comment?.trim() || prefill?.trim() || "";
  const shouldFocus = options?.focus !== false;
  const exactExisting = attachedQuotes.value.find(
    item => quoteDedupKey(item) === key && (item.comment?.trim() || "") === incomingComment,
  );
  if (exactExisting) {
    toast.info("该片段已在引用列表中");
    if (shouldFocus) focusQuoteComment(exactExisting.id);
    return "duplicate";
  }
  const emptyExisting = incomingComment
    ? attachedQuotes.value.find(item => quoteDedupKey(item) === key && !item.comment?.trim())
    : undefined;
  if (emptyExisting) {
    emptyExisting.comment = incomingComment;
    toast.info("已更新该引用的回复");
    if (shouldFocus) focusQuoteComment(emptyExisting.id);
    return "updated";
  }
  if (attachedQuotes.value.length >= maxAttachedQuotes) {
    toast.info(`单次最多附带 ${maxAttachedQuotes} 条引用`);
    return "limit";
  }
  const id = quote.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  const normalized: ScienceQuote = {
    ...quote,
    id,
    comment: incomingComment || undefined,
  };
  attachedQuotes.value = [...attachedQuotes.value, normalized];
  if (shouldFocus) focusQuoteComment(id);
  return "added";
}

// 解释、翻译固定走单聊立即发送；生成中或内核还不能用时退回挂到输入框，返回是否已发送。
function sendQuickQuote(quote: ScienceQuote, instruction: string): boolean {
  const normalized: ScienceQuote = {
    ...quote,
    id: quote.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    comment: instruction,
  };
  const restore = () => {
    mode.value = "single";
    attachQuote(normalized, instruction);
  };
  if (props.streaming || !singleReady.value) {
    restore();
    return false;
  }
  emit("sendSingle", { prompt: buildQuotedPrompt("", [normalized]), quotes: [normalized], restore });
  return true;
}

function sendQuickSingle(prompt: string): boolean {
  const restore = () => {
    mode.value = "single";
    putBack(prompt);
  };
  if (props.streaming || !singleReady.value) {
    restore();
    void nextTick(() => textareaRef.value?.focus());
    return false;
  }
  emit("sendSingle", { prompt, restore });
  return true;
}

function sendQuickRoundtable(prompt: string): boolean {
  if (props.streaming || !roundtableReady.value) {
    mode.value = "roundtable";
    draft.value = prompt;
    void nextTick(() => textareaRef.value?.focus());
    return false;
  }
  emit("sendRoundtable", {
    prompt,
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    openingMode: openingMode.value,
    enablePeerReview: enablePeerReview.value,
    enableSynthesis: enableSynthesis.value,
    maxIterations: maxIterations.value,
    stopOnConsensus: stopOnConsensus.value,
    workflowInstructions: workflowInstructions.value.trim() || undefined,
  });
  return true;
}

defineExpose({
  fillSeatMention: insertSeatMention,
  focus: () => textareaRef.value?.focus(),
  attachQuote,
  sendQuickQuote,
  sendQuickSingle,
  sendQuickRoundtable,
  roundtableBlock: () => roundtableBlock.value,
});
</script>

<style scoped lang="scss">
.composerDock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  flex-shrink: 0;
  width: min(100%, 784px);
  margin: 0 auto;
  padding: var(--uiSpace4) var(--uiSpace12) var(--uiSpace16);
  box-sizing: border-box;

  // 不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）。
  @media (max-width: 640px) {
    :where(:root:not(.moduleSplit)) & { padding-bottom: calc(var(--uiSpace12) + env(safe-area-inset-bottom)); }
  }
  @container codaPane (max-width: 640px) {
    padding-bottom: calc(var(--uiSpace12) + env(safe-area-inset-bottom));
  }

  .statusBannerSlot {
    min-width: 0;
  }

  .followUpBanner {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace4) var(--uiSpace12);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontLabel);
  }

  .inputShell {
    position: relative;
    isolation: isolate;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12) var(--uiSpace12) var(--uiSpace10);
    border-radius: var(--uiRadiusLg);
    background: var(--uiMaterialGlass);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    @media (prefers-reduced-transparency: reduce), (forced-colors: active) {
      box-shadow: var(--uiShadowFloat);
    }

    &:focus-within {
      background: var(--uiGlassMenu);
    }

    .mentionAutocomplete {
      position: absolute;
      left: 0;
      bottom: calc(100% + var(--uiSpace6));
      z-index: var(--uiZPopover);
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 220px;
      max-width: 320px;
      padding: var(--uiSpace6);
      border-radius: var(--uiRadiusLg);
      background: var(--uiGlassMenu);
      box-shadow: var(--uiShadowFloat);

      .mentionCandidate {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        height: 34px;
        padding: 0 var(--uiMenuItemPaddingX);
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: transparent;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &.active { background: var(--uiFillDefault); }
        &:focus-visible { outline: none; background: var(--uiFillDefault); }

        .mentionRole { font-weight: 600; color: var(--uiBrandText); }
        .mentionModel { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
      }
    }

    .quotesTray {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);

      .quotesTrayHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: 0 var(--uiSpace4);
        font-size: var(--uiFontCaption);
        color: var(--uiTextSecondary);

        .trayCount { font-weight: 500; }

        .trayClearBtn {
          padding: 0 var(--uiSpace6);
          height: 20px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          cursor: pointer;

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        }
      }

      .quotesTrayList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        max-height: 260px;
        overflow-y: auto;
      }
    }

    .quoteChip {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace8) var(--uiSpace8) var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .quoteChipTop {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
      }

      .quoteChipIcon {
        flex-shrink: 0;
        color: var(--uiBrandText);
      }

      .quoteIndexBadge {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        min-width: 22px;
        height: 18px;
        padding: 0 var(--uiSpace4);
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        font-weight: 600;
      }

      .quoteChipSource {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .quoteChipText {
        display: -webkit-box;
        overflow: hidden;
        padding-left: var(--uiSpace8);
        border-left: 2px solid var(--uiBorderControl);
        color: var(--uiTextPrimary);
        font-family: var(--uiFontSerif);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        white-space: pre-wrap;
        overflow-wrap: anywhere;
        -webkit-box-orient: vertical;
        -webkit-line-clamp: 2;
      }

      .quoteChipRemove {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        justify-content: center;
        width: 22px;
        height: 22px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }

        &:active {
          transform: scale(0.92);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }
      }

      .quoteCommentRow {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace6);
        padding: var(--uiSpace4) var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiBgElevated);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        // 与 textInput 一致：聚焦只换底板，不加描边（D15、D64）。
        &:focus-within {
          background: var(--uiInputFocusBg);
        }

        .quoteCommentIcon {
          flex-shrink: 0;
          margin-top: 3px;
          color: var(--uiBrandText);
        }

        .quoteCommentInput {
          flex: 1;
          min-width: 0;
          min-height: 20px;
          max-height: 84px;
          padding: 0;
          border: 0;
          outline: none;
          resize: none;
          background: transparent;
          color: var(--uiTextPrimary);
          font-family: inherit;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          caret-color: var(--uiBrand);

          &::placeholder {
            color: var(--uiTextTertiary);
          }
        }
      }
    }

    .composerTextarea {
      width: 100%;
      min-height: 44px;
      max-height: 180px;
      padding: 0 var(--uiSpace4);
      box-sizing: border-box;
      border: 0;
      outline: none;
      resize: vertical;
      background: transparent;
      color: var(--uiTextPrimary);
      font-family: inherit;
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
      caret-color: var(--uiBrand);

      &::placeholder { color: var(--uiTextTertiary); }
    }

    .composerBottomActions {
      container-type: inline-size;
      container-name: composerBottom;
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6) var(--uiSpace8);

      .composerControls {
        display: flex;
        flex-wrap: nowrap;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: min(100%, 160px);
        flex: 1 1 0;

        .modeSegmented {
          position: relative;
          display: inline-grid;
          grid-template-columns: repeat(2, minmax(0, 1fr));
          flex-shrink: 0;
          padding: var(--uiSpace2);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);

          .modeSlider {
            position: absolute;
            top: var(--uiSpace2);
            bottom: var(--uiSpace2);
            left: var(--uiSpace2);
            width: calc(50% - var(--uiSpace2));
            border-radius: var(--uiRadiusFull);
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);
            pointer-events: none;
            transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

            &.roundtable {
              transform: translateX(100%);
            }
          }

          .modeTabBtn {
            position: relative;
            z-index: 1;
            height: 24px;
            padding: 0 var(--uiSpace10);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            white-space: nowrap;
            cursor: pointer;
            transition: color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover:not(:disabled) { color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
            &:disabled { opacity: 0.4; cursor: not-allowed; }
            &[aria-selected="true"] {
              color: var(--uiTextPrimary);
            }
          }
        }

        .kernelSlot {
          flex: 0 1 auto;
          min-width: 28px;
          max-width: 196px;
        }

        .accessBtn {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          gap: var(--uiSpace4);
          flex: none;
          min-width: 28px;
          height: 28px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          white-space: nowrap;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }

          &.full {
            color: var(--uiDangerText);

            &:has(span) { padding: 0 var(--uiSpace8); }
          }
        }

        .roundtableTriggerBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;
          height: 28px;
          max-width: 300px;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          white-space: nowrap;
          cursor: pointer;
          user-select: none;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.97); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
          &.open { background: var(--uiBrandTint); color: var(--uiBrandText); }
          &.warn:not(.open) { background: var(--uiWarningTint); color: var(--uiWarningText); }

          .triggerDots {
            display: inline-flex;
            align-items: center;
            gap: 3px;
            flex-shrink: 0;

            .triggerDot {
              width: 6px;
              height: 6px;
              border-radius: var(--uiRadiusFull);
            }
          }

          .triggerLabel {
            overflow: hidden;
            text-overflow: ellipsis;
          }

          .triggerCount {
            color: var(--uiTextTertiary);
            flex-shrink: 0;
          }

          &.open .triggerCount {
            color: inherit;
            opacity: 0.8;
          }

          .triggerWarnIcon {
            flex-shrink: 0;
            color: var(--uiWarningIcon);
          }

          .triggerChevron {
            flex-shrink: 0;
            transition: transform var(--uiDurationFast) var(--uiEaseStandard);
            &.open { transform: rotate(180deg); }
          }
        }

        .pinnedNotice {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          height: 24px;
          padding: 0 var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          line-height: 1;
          font-weight: 500;
          font-variant-numeric: tabular-nums;
          white-space: nowrap;
        }
      }

      .sendButtons {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        flex-shrink: 0;
        margin-left: auto;
      }

      @container composerBottom (max-width: 440px) {
        .composerControls .roundtableTriggerBtn .triggerDots {
          display: none;
        }

        .composerControls .pinnedNotice {
          padding: 0 var(--uiSpace6);

          .pinnedText {
            display: none;
          }
        }
      }
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .composerDock .inputShell .composerBottomActions .composerControls .modeSegmented .modeSlider,
  .composerDock .inputShell .composerBottomActions .composerControls .roundtableTriggerBtn {
    transition: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .composerDock {
    .quoteChipRemove,
    .quoteCommentRow {
      transition: none;
    }
  }
}
</style>
