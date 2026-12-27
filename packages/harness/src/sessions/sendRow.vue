<template>
  <div class="sendRow">
    <!-- 整行都能点开；标题与箭头各是一个按钮，键盘也能用 -->
    <div class="sendHead" data-quote-skip="1" @click="emit('toggle')">
      <span class="sendMark" :data-status="state.tone" aria-hidden="true"><icon-arrow-right :size="15" /></span>
      <sessionTitle :title="title" :kernel="kernel" :peer="peer" :hint="peer && peerSource(peer)" :size="15" />
      <fullAccessMark v-if="letter?.full" />
      <span class="rowState" :class="{ error: state.tone === 'error' }" :title="state.hint">{{ state.word }}</span>
      <button type="button" class="sendToggle" :aria-expanded="Boolean(open)" aria-label="消息全文与回复" @click.stop="emit('toggle')">
        <icon-chevron-right class="rowChevron" :class="{ open }" :size="14" aria-hidden="true" />
      </button>
    </div>
    <div v-if="open" class="sendDetail">
      <letterBody v-if="message" :notice="{ detail: message }" label="发出的消息" :directory="directory" :remoteFiles="remoteFiles" />
      <template v-if="reply">
        <div class="sendReply" data-quote-skip="1"><icon-message-reply :size="14" aria-hidden="true" />回复</div>
        <letterBody :notice="{ detail: reply }" label="对方的回复" :directory="directory" :remoteFiles="remoteFiles" :foreign="isForeign(peer)" />
      </template>
      <p v-else-if="problem" class="sendProblem">{{ problem }}</p>
    </div>
  </div>
</template>

<script setup lang="ts">
// 发给另一个会话的消息（`sessionSend`）：箭头的颜色与末尾几个字是状态，点开看消息全文与回复（harnessSessionToolkitDesign §7）。
// 状态从来往记录里按编号查；记录里没有时按这次调用的结果显示。
import { computed, inject } from "vue";
import { IconArrowRight, IconChevronRight, IconMessageReply } from "@tabler/icons-vue";
import type { AcpToolCall } from "@coda/contracts/harnessAcp";
import type { SessionLetterStatus } from "@coda/contracts/harnessSessions";
import letterBody from "../rows/letterBody.vue";
import { sessionCallOf, sessionResultOf, toolState } from "../rows/toolMeta";
import fullAccessMark from "./fullAccessMark.vue";
import { isForeign, letterWords, needsOwner, peerSource, peerTitle, sessionKernel, sessionLinksKey, sessionReplyKey } from "./sessionLinks";
import sessionTitle from "./sessionTitle.vue";

const props = defineProps<{
  tool: AcpToolCall;
  open?: boolean;
  /** 所在回合还在进行：不在进行时，没发完的不再显示成发送中。 */
  live?: boolean;
  directory?: string;
  remoteFiles?: boolean;
}>();
const emit = defineEmits<{ toggle: [] }>();
const slot = inject(sessionLinksKey, null);
const findReply = inject(sessionReplyKey, null);

const text = (value: unknown) => (typeof value === "string" ? value : "");
const args = computed(() => sessionCallOf(props.tool)?.args ?? {});
const result = computed(() => sessionResultOf(props.tool));
const message = computed(() => text(args.value.message));
const target = computed(() => text(args.value.session));

const letters = computed(() => slot?.links.value?.letters ?? []);
const letterId = computed(() => text(result.value?.letterId));
const letter = computed(() => letters.value.find(({ id }) => id === letterId.value));
const peer = computed(() => letter.value?.to ?? slot?.links.value?.peers.find(item => item.peer.key === target.value)?.peer);
const title = computed(() => (peer.value ? peerTitle(peer.value) : text(result.value?.title) || "另一个会话"));
const kernel = computed(() => peer.value?.kernel ?? sessionKernel(target.value));

const problem = computed(() => letter.value?.error || text(result.value?.error) || (letterId.value ? "" : props.tool.output?.trim() ?? ""));

type SendState = { word: string; tone?: "running" | "waiting" | "error"; hint?: string };

function stateOf(status: SessionLetterStatus, hint?: string): SendState {
  const tone = status === "running" ? "running" : needsOwner(status) ? "waiting" : status === "failed" ? "error" : undefined;
  return { word: letterWords[status], tone, hint };
}

const state = computed<SendState>(() => {
  if (letter.value) {
    const { status, replied, reason, error } = letter.value;
    if (status === "done" && replied && args.value.wantReply !== false) return { word: "已回复" };
    // 主人撤回的没有原因，其余是退出或会话移除时断开的
    return status === "cancelled" && !error ? { word: "已撤回" } : stateOf(status, error ?? reason);
  }
  const called = toolState(props.tool.status);
  if (called === "running" || called === "pending") return props.live ? { word: "发送中", tone: "running" } : { word: "已停止" };
  if (called === "failed" || (!letterId.value && props.tool.output)) return stateOf("failed", problem.value);
  const status = text(result.value?.status) as SessionLetterStatus;
  // 结果里写的是刚发出时的情况，过后只有已经结束的还算数
  const settled = status === "done" || status === "failed" || status === "cancelled";
  return letterWords[status] && (settled || props.live) ? stateOf(status, text(result.value?.error ?? result.value?.reason)) : { word: "已发送" };
});

/** 只在点开后找；找到的不会再变。 */
const fullReply = computed<string>(found => found || (props.open && letterId.value && findReply?.(letterId.value)) || "");
const reply = computed(() => fullReply.value || letters.value.find(({ kind, about }) => kind === "reply" && about === letterId.value)?.excerpt || "");
</script>

<style scoped lang="scss">
@use "../rows/dockStyle" as dock;
@use "../rows/rowStyle" as *;

.sendRow {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

// 图标与文字对齐过程步骤那一列，悬停底板向外多出一点。
.sendHead {
  @include row;
  align-self: flex-start;
  width: auto;
  max-width: calc(100% + var(--uiSpace8));
  margin-left: calc(-1 * var(--uiSpace8));
  gap: var(--uiSpace10);

  .sendMark { @include dock.mark; }
  .rowState { flex-shrink: 0; }
}

.sendToggle {
  display: grid;
  flex-shrink: 0;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusXs);
  background: transparent;
  color: inherit;
  cursor: pointer;

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

// 与步骤展开后相同：左侧细线在图标中线上，内容与文字对齐。
.sendDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
  margin: var(--uiSpace4) 0 var(--uiSpace4) 7px;
  padding-left: calc(var(--uiSpace10) + 7px);
  border-left: 1px solid var(--uiBorderDefault);
}

.sendReply {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.sendProblem {
  margin: 0;
  color: var(--uiDangerText);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
