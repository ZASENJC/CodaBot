<template>
  <div class="letterDivider">
    <div class="dividerLine" data-quote-skip="1">
      <!-- 整段都能点开；标题与箭头各是一个按钮，键盘也能用 -->
      <div class="dividerHead" :class="{ foldable }" @click="foldable && emit('toggle')">
        <component :is="mark.icon" class="dividerIcon" :size="14" aria-hidden="true" />
        <span class="dividerKind">{{ mark.label }}</span>
        <sessionTitle v-if="title" class="dividerTitle" :title="title" :kernel="kernel" :peer="peer" :hint="head.source" />
        <fullAccessMark v-if="letter?.full" />
        <button v-if="foldable" type="button" class="dividerToggle" :aria-expanded="Boolean(open)" :aria-label="`${mark.label}全文`" @click.stop="emit('toggle')">
          <icon-chevron-right class="rowChevron" :class="{ open }" :size="14" aria-hidden="true" />
        </button>
      </div>
    </div>
    <letterBody v-if="foldable && open" :notice="{ detail: text }" :label="`${mark.label}全文`" :directory="directory" :remoteFiles="remoteFiles" :foreign="foreign" />
  </div>
</template>

<script setup lang="ts">
// 其他会话送来的消息、回复与到点的提醒：会话里的一条分界，写明来自哪个会话，点开看全文，不画成主人的气泡（harnessSessionToolkitDesign §7）。
import { computed, inject, type Component } from "vue";
import { IconAlarm, IconChevronRight, IconMail, IconMessageReply } from "@tabler/icons-vue";
import { kernelLabels } from "@coda/contracts/harnessKernels";
import type { SessionPeer } from "@coda/contracts/harnessSessions";
import letterBody from "../rows/letterBody.vue";
import type { SessionLetterHead } from "../rows/userText";
import fullAccessMark from "./fullAccessMark.vue";
import { isForeign, sessionLinksKey } from "./sessionLinks";
import sessionTitle from "./sessionTitle.vue";

const props = defineProps<{
  head: SessionLetterHead;
  text: string;
  open?: boolean;
  directory?: string;
  remoteFiles?: boolean;
}>();
const emit = defineEmits<{ toggle: [] }>();
const slot = inject(sessionLinksKey, null);

const marks: Record<SessionLetterHead["kind"], { icon: Component; label: string }> = {
  message: { icon: IconMail, label: "来信" },
  reply: { icon: IconMessageReply, label: "回复" },
  wake: { icon: IconAlarm, label: "提醒" },
};
const kernels = Object.keys(kernelLabels) as SessionPeer["kernel"][];

const mark = computed(() => marks[props.head.kind]);
/** 来源以内核名称开头（如「Codex · 工程名」），记录里已经没有这条消息时也认得出。 */
const kernel = computed(() => kernels.find(id => props.head.source?.startsWith(`${kernelLabels[id]} · `)));
/** 回复写的是原消息的编号，对方是原消息的收件方。 */
const letter = computed(() => slot?.links.value?.letters.find(({ id }) => id === props.head.id));
const peer = computed(() => (props.head.kind === "reply" ? letter.value?.to : letter.value?.from));
/** 提醒是会话写给自己的。 */
const foreign = computed(() => props.head.kind !== "wake" && isForeign(peer.value));
/** 以记录里现在的标题为准，开头里写的是送达时给模型看的名称；提醒没有对方，直接写它的第一行。 */
const title = computed(() => peer.value?.title || props.head.title || (props.head.kind === "wake" ? props.text.split("\n", 1)[0] : ""));
const foldable = computed(() => Boolean(props.text.trim()));
</script>

<style scoped lang="scss">
@use "../rows/rowStyle" as *;

// 分界在一条消息的头上，离上一条的操作行远一点。
.letterDivider {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  margin-top: var(--uiSpace6);
}

// 与压缩分界同一种样子：小字居中，两侧细线。
.dividerLine {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;

  &::before,
  &::after {
    content: "";
    flex: 1 0 var(--uiSpace24);
    height: 1px;
    background: var(--uiBorderDefault);
  }
}

.dividerHead {
  @include row;
  gap: var(--uiSpace6);
  width: auto;
  min-height: 0;
  padding: 0 var(--uiSpace4);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  &:not(.foldable) {
    cursor: default;

    &:hover {
      background: transparent;
      color: var(--uiTextTertiary);
    }
  }

  .dividerIcon,
  .dividerKind { flex-shrink: 0; }

  .dividerTitle { color: var(--uiTextSecondary); }
}

.dividerToggle {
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
</style>
