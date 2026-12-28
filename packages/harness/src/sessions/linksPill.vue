<template>
  <popoverPanel v-if="item" v-model:visible="open" placement="top-start" :width="360" panelLabel="会话来往">
    <template #reference>
      <button type="button" class="linksPill" :class="{ quiet: !tone, open }" :aria-label="label" :title="label">
        <span class="pillTally">
          <span class="linkMark" :data-status="tone" aria-hidden="true"><component :is="item.peers.length ? IconMessages : IconAlarm" :size="14" /></span>
          <template v-if="item.peers.length">{{ item.peers.length }}</template>
        </span>
        <span v-if="word" class="pillName">{{ word }}</span>
      </button>
    </template>
    <div class="linksPanel" @click.capture="skipRepeat">
      <div v-if="paused" class="linkRow pausedRow">
        <span class="linkMark" data-status="waiting" aria-hidden="true"><icon-player-pause :size="14" /></span>
        <span class="linkTitle">已连续来往 {{ item.limit }} 轮</span>
        <actionButton variant="secondary" :loading="acting === 'resume'" :disabled="Boolean(acting)" @click="act('resume', () => resumeLetters(item!.key))">继续</actionButton>
      </div>

      <!-- 还没送到的消息与还没到点的提醒 -->
      <ul v-if="pending.length" class="linkList">
        <li v-for="line in pending" :key="line.id" class="linkRow">
          <component :is="line.peer ? 'button' : 'div'" class="linkMain" :type="line.peer ? 'button' : undefined" :title="line.hint" @click="line.peer && jump(line.peer)">
            <span class="linkMark" :data-status="line.tone" aria-hidden="true"><component :is="line.icon" :size="14" /></span>
            <launchIcon v-if="line.peer" :launch="line.peer.kernel" :size="14" />
            <span class="linkTitle">{{ line.title }}</span>
            <span v-if="line.note" class="linkNote">{{ line.note }}</span>
          </component>
          <actionButton v-if="line.status === 'needsOwner'" variant="secondary" :loading="acting === `deliver:${line.id}`" :disabled="Boolean(acting)" @click="act(`deliver:${line.id}`, () => deliverLetter(line.id))">投递</actionButton>
          <actionButton iconOnly aria-label="撤回" title="撤回" :loading="acting === `cancel:${line.id}`" :disabled="Boolean(acting)" @click="act(`cancel:${line.id}`, () => cancelLetter(line.id))">
            <icon-x :size="14" aria-hidden="true" />
          </actionButton>
          <p v-if="line.text" class="linkText" tabindex="0">{{ line.text }}</p>
        </li>
      </ul>

      <!-- 来往过的会话 -->
      <ul v-if="peers.length" class="linkList">
        <li v-for="{ peer, allowed, running } in peers" :key="peer.key" class="linkRow">
          <button type="button" class="linkMain" :title="peerSource(peer)" @click="jump(peer)">
            <launchIcon :launch="peer.kernel" :size="14" />
            <span class="linkTitle">{{ peerTitle(peer) }}</span>
            <span v-if="running" class="linkMark" data-status="running" role="img" aria-label="正在跑" title="正在跑"><i class="linkDot" /></span>
          </button>
          <actionButton v-if="allowed" iconOnly aria-label="撤回「之后都允许」" title="之后都允许，点一下撤回" :loading="acting === `revoke:${peer.key}`" :disabled="Boolean(acting)" @click="act(`revoke:${peer.key}`, () => revokePeer(item!.key, peer.key))">
            <icon-lock-open :size="14" aria-hidden="true" />
          </actionButton>
          <actionButton v-if="running" iconOnly aria-label="停止" title="停止" :loading="acting === `stop:${peer.key}`" :disabled="Boolean(acting)" @click="act(`stop:${peer.key}`, () => stopPeer(item!.key, peer.key))">
            <icon-player-stop-filled :size="14" aria-hidden="true" />
          </actionButton>
        </li>
      </ul>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
// 输入框上方的会话来往（harnessSessionToolkitDesign §7）：胶囊显示来往过几个会话，有消息等主人处理时换警告色并写明；
// 点开投递、继续或撤回没送到的消息，停止对方，撤回「之后都允许」。
import { computed, inject, ref, watch, type Component } from "vue";
import { IconAlarm, IconArrowLeft, IconArrowRight, IconLockOpen, IconMessages, IconPlayerPause, IconPlayerStopFilled, IconX } from "@tabler/icons-vue";
import type { SessionLetterStatus, SessionPeer } from "@coda/contracts/harnessSessions";
import { useHost } from "../host";
import launchIcon from "../remote/launchIcon.vue";
import { cancelLetter, deliverLetter, resumeLetters, revokePeer, stopPeer } from "./sessionsApi";
import { isPending, letterWords, needsOwner, peerSource, peerTitle, sessionLinksKey } from "./sessionLinks";

/** `text`：等主人投递的消息，全文显示在这一行下面。 */
type PendingLine = { id: string; status: SessionLetterStatus; tone?: "waiting"; icon: Component; peer?: SessionPeer; title: string; note?: string; text?: string; hint: string };

const { toast, components: { actionButton, popoverPanel } } = useHost();
const slot = inject(sessionLinksKey, null);
const open = ref(false);
/** 正在执行的操作，同一时间只做一个。 */
const acting = ref("");

const item = computed(() => slot?.links.value);
const waiting = computed(() => item.value?.letters.filter(isPending) ?? []);
const paused = computed(() => waiting.value.some(({ status }) => status === "paused"));
/** 要主人处理的，先说投递。 */
const urgent = computed(() => (waiting.value.some(({ status }) => status === "needsOwner") ? "needsOwner" : paused.value ? "paused" : undefined));
/** 正在处理这个会话的消息的各方。它们忙不忙只在读取时看一眼，来往的状态则随时会更新。 */
const serving = computed(() => new Set(item.value?.letters.filter(({ status, to }) => status === "running" && to.key !== item.value?.key).map(({ to }) => to.key)));
const peers = computed(() => item.value?.peers.map(known => ({ ...known, running: known.running || serving.value.has(known.peer.key) })) ?? []);
const tone = computed(() => (urgent.value ? "waiting" : serving.value.size ? "running" : undefined));

const pending = computed<PendingLine[]>(() => waiting.value.map(({ id, kind, status, from, to, excerpt, text, reason }) => {
  const out = to.key !== item.value?.key;
  const peer = out ? to : from;
  // 原因是对着发起方说的：送给这个会话的不写，提醒没到点时写的是在等什么
  const why = out || (!from && status === "waiting") ? reason : undefined;
  return {
    id,
    status,
    tone: needsOwner(status) ? "waiting" : undefined,
    icon: kind === "wake" ? IconAlarm : out ? IconArrowRight : IconArrowLeft,
    peer,
    title: peer ? peerTitle(peer) : why || "提醒",
    // 排队的写原因，其余写内容
    note: text ? why : out && status === "waiting" ? why || letterWords.waiting : excerpt,
    text,
    hint: [why, excerpt].filter(Boolean).join("\n"),
  };
}));

/** 只有提醒时没有会话数，写它在等什么。 */
const word = computed(() => (urgent.value ? letterWords[urgent.value] : item.value?.peers.length ? "" : pending.value[0]?.title));
const label = computed(() => ["会话来往", item.value?.peers.length && `${item.value.peers.length} 个会话`, word.value].filter(Boolean).join(" · "));

function jump(peer: SessionPeer) {
  open.value = false;
  slot?.open(peer);
}

/** 连点的第二下可能落在挪上来的另一条上，不算。 */
function skipRepeat(event: MouseEvent) {
  if (event.detail > 1) event.stopPropagation();
}

async function act(name: string, run: () => Promise<void>) {
  if (acting.value) return;
  acting.value = name;
  try {
    await run();
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "操作失败，请重试");
  }
  // 列表更新后才放开按钮。
  await slot?.refresh();
  acting.value = "";
}

watch(open, value => { if (value) void slot?.refresh(); });
</script>

<style scoped lang="scss">
@use "../rows/dockStyle" as *;

.linksPill {
  @include pill;

  .pillName { max-width: 160px; }
}

.linkMark { @include mark; }

.linksPanel {
  @include list;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.linkList {
  margin: 0;
  padding: 0;
  list-style: none;
}

.linkRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
}

// 太长时在这里滚动，投递与撤回按钮始终看得到。
.linkText {
  flex: 0 0 100%;
  max-height: 160px;
  margin: 0;
  padding: 0 var(--uiSpace8) var(--uiSpace4);
  overflow-y: auto;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  overflow-wrap: anywhere;
  white-space: pre-wrap;
}

.pausedRow {
  gap: var(--uiSpace8);
  min-height: 32px;
  padding-left: var(--uiSpace8);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);

  .linkTitle { margin-right: auto; }
}

.linkMain {
  @include item;
  flex: 1;

  &:is(div) {
    cursor: default;

    &:hover { background: transparent; }
  }

  // 标题再长，后面的原因或内容也留出位置。
  .linkTitle:has(+ .linkNote) { max-width: 60%; }

  .linkNote {
    flex: 1 1 0;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.linkTitle {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.linkDot {
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: currentColor;
}
</style>
