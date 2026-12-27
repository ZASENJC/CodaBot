<template>
  <div class="noticeRow" :class="[notice.kind, { divider, wraps, letter: notice.letter }]" :data-tone="tone" :data-quote-skip="notice.letter ? undefined : '1'">
    <div class="noticeLine" data-quote-skip="1">
      <component :is="foldable ? 'button' : 'div'" v-bind="headAttrs" class="noticeHead" @click="foldable && emit('toggle')">
        <span v-if="running" class="rowPulse" aria-hidden="true" />
        <component :is="icon" v-else-if="!divider" class="noticeIcon" :size="15" aria-hidden="true" />
        <span class="noticeText" :class="{ shimmer: running }">{{ notice.text }}</span>
        <icon-chevron-right v-if="foldable" class="rowChevron" :class="{ open }" :size="14" aria-hidden="true" />
      </component>
      <actionButton v-if="action" variant="secondary" class="noticeAction" :loading="acting" @click="act">{{ action.label }}</actionButton>
    </div>
    <letterBody v-if="notice.letter && (open || !foldable)" :notice="notice" :directory="directory" :remoteFiles="remoteFiles" />
    <pre v-else-if="open && notice.detail && !notice.letter" class="noticeDetail" tabindex="0" aria-label="详细内容">{{ notice.detail }}</pre>
  </div>
</template>

<script setup lang="ts">
// 内核的过程提示：压缩与自己接着做是会话里的分界，其余（审查、改用模型、内核命令、自动审核、警告、失败原因）各占一行；
// 有细节的点开看，能处理的（重试、放行）在行尾给一个按钮。
import { computed, inject, ref, type Component } from "vue";
import { IconAlertCircle, IconAlertTriangle, IconChevronRight, IconEye, IconPlayerPlay, IconShield, IconShieldX, IconSlash, IconSwitchHorizontal, IconWebhook } from "@tabler/icons-vue";
import type { AcpNotice } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { kernelRowSlotKey } from "./kernelRowSlot";
import letterBody from "./letterBody.vue";
import type { RowNotice } from "./toolMeta";

const props = defineProps<{
  notice: RowNotice;
  open?: boolean;
  /** 所在回合还在进行：不在进行的提示不再显示成执行中。 */
  live?: boolean;
  directory?: string;
  remoteFiles?: boolean;
}>();
const emit = defineEmits<{ toggle: [] }>();

const { components: { actionButton } } = useHost();
const slot = inject(kernelRowSlotKey, null);
const acting = ref(false);

const icons: Record<AcpNotice["kind"], Component> = {
  compact: IconAlertTriangle,
  resume: IconPlayerPlay,
  review: IconEye,
  hook: IconWebhook,
  model: IconSwitchHorizontal,
  guard: IconShield,
  command: IconSlash,
  warning: IconAlertTriangle,
  error: IconAlertCircle,
};

const running = computed(() => Boolean(props.live && props.notice.running));
const divider = computed(() => (props.notice.kind === "compact" || props.notice.kind === "resume") && !props.notice.failed);
const icon = computed(() => {
  const { kind, failed } = props.notice;
  if (failed && kind === "guard") return IconShieldX;
  return failed && kind !== "compact" ? IconAlertCircle : icons[kind];
});
const tone = computed(() => {
  if (props.notice.kind === "error") return "danger";
  return props.notice.failed || props.notice.kind === "warning" ? "warning" : undefined;
});
/** 原因要看全，不截成一行。 */
const wraps = computed(() => Boolean(tone.value));
/** 带警告的来信一直展开，不能收起。 */
const foldable = computed(() => Boolean(props.notice.detail) && !(props.notice.letter && props.notice.kind === "warning"));
const headAttrs = computed(() => (foldable.value ? { type: "button", "aria-expanded": Boolean(props.open) } : { role: "note" }));
const action = computed(() => slot?.noticeAction(props.notice));

async function act() {
  if (!action.value || acting.value) return;
  acting.value = true;
  try {
    await action.value.run();
  } finally {
    acting.value = false;
  }
}
</script>

<style scoped lang="scss">
@use "./rowStyle" as *;

.noticeRow {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.noticeLine {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

// 图标与文字对齐过程步骤那一列，悬停底板向外多出一点。
.noticeHead {
  @include row;
  gap: var(--uiSpace10);
  width: auto;
  max-width: calc(100% + var(--uiSpace8));
  margin-left: calc(-1 * var(--uiSpace8));

  &:is(div) {
    cursor: default;

    &:hover {
      background: transparent;
      color: var(--uiTextSecondary);
    }
  }

  .noticeIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .noticeText {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.wraps .noticeHead {
  align-items: flex-start;
  -webkit-user-select: text;
  user-select: text;

  .noticeText {
    color: var(--uiTextPrimary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  // 首行文字与图标对齐。
  .noticeIcon,
  .rowChevron { margin-top: calc((var(--uiLineBodySm) - 15px) / 2); }
}

.noticeRow[data-tone="danger"] .noticeIcon { color: var(--uiDangerIcon); }
.noticeRow[data-tone="warning"] .noticeIcon { color: var(--uiWarningIcon); }

.noticeAction { flex-shrink: 0; }

// 来信的分界总在一条消息的头上，离上一条的操作行远一点。
.letter.divider { margin-top: var(--uiSpace6); }

// 分界：小字居中，两侧细线，与远程终端会话里的压缩分界一致。
.divider .noticeLine {
  &::before,
  &::after {
    content: "";
    flex: 1;
    height: 1px;
    background: var(--uiBorderDefault);
  }

  .noticeHead {
    min-height: 0;
    margin-left: 0;
    padding: 0 var(--uiSpace4);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }
}

.noticeDetail {
  margin: 0;
  max-height: 280px;
  padding: var(--uiSpace10) var(--uiSpace12);
  overflow: auto;
  overscroll-behavior: contain;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }
}
</style>
