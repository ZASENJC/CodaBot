<template>
  <section class="planCard" aria-label="计划">
    <header class="planHead" data-quote-skip="1">
      <icon-list-check class="planIcon" :size="16" aria-hidden="true" />
      <strong>计划</strong>
      <actionButton iconOnly aria-label="复制计划" title="复制" @click="copy">
        <component :is="copied ? IconCheck : IconCopy" :size="14" aria-hidden="true" />
      </actionButton>
      <actionButton
        v-if="long && !pending"
        iconOnly
        :aria-expanded="Boolean(open)"
        :aria-label="open ? '收起计划' : '展开计划'"
        :title="open ? '收起' : '展开'"
        @click="emit('toggle')">
        <icon-chevron-down class="planChevron" :class="{ open }" :size="14" aria-hidden="true" />
      </actionButton>
    </header>

    <div class="planBody" :class="{ clipped, plain: !messageMarkdown }">
      <component :is="messageMarkdown" v-if="messageMarkdown" :content="text" :streaming="false" :directory="directory" :remoteImages="false" :localFiles="!remoteFiles" />
      <template v-else>{{ text }}</template>
    </div>

    <footer v-if="pending" class="planFoot" data-quote-skip="1">
      <textInput v-model="feedback" class="planFeedback" size="small" :disabled="deciding" placeholder="想改哪里（可不填）" aria-label="给计划的留言" @keydown.enter.prevent="feedback.trim() && decide('revise')" />
      <actionButton size="small" :disabled="deciding" @click="decide('revise')">继续规划</actionButton>
      <actionButton variant="ink" size="small" :disabled="deciding" @click="decide('approve')">按计划执行</actionButton>
    </footer>
  </section>
</template>

<script setup lang="ts">
// 内核交出的计划：完整 Markdown，等主人决定时带「按计划执行 / 继续规划」与留言；定过之后长计划收起，只留开头。
import { computed, inject, onBeforeUnmount, ref } from "vue";
import { IconCheck, IconChevronDown, IconCopy, IconListCheck } from "@tabler/icons-vue";
import type { AcpPlanDecision } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { kernelRowSlotKey } from "./kernelRowSlot";

const props = defineProps<{
  planId: string;
  text: string;
  open?: boolean;
  directory?: string;
  remoteFiles?: boolean;
}>();
const emit = defineEmits<{ toggle: [] }>();

const { remote, toast, components: { actionButton, messageMarkdown, textInput } } = useHost();
const slot = inject(kernelRowSlotKey, null);
const feedback = ref("");
const deciding = ref(false);
const copied = ref(false);
let copiedTimer: ReturnType<typeof setTimeout> | undefined;

const pending = computed(() => Boolean(slot?.planPending(props.planId)));
const long = computed(() => props.text.length > 900 || props.text.split("\n").length > 16);
const clipped = computed(() => long.value && !pending.value && !props.open);

async function decide(decision: AcpPlanDecision["decision"]) {
  if (!slot || deciding.value) return;
  deciding.value = true;
  try {
    if (await slot.decidePlan(props.planId, { decision, feedback: feedback.value.trim() || undefined })) feedback.value = "";
  } finally {
    deciding.value = false;
  }
}

async function copy() {
  try {
    if (remote.writeClipboard) await remote.writeClipboard(props.text);
    else await navigator.clipboard.writeText(props.text);
    copied.value = true;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => { copied.value = false; }, 1600);
  } catch {
    toast.error("复制失败，请重试");
  }
}

onBeforeUnmount(() => clearTimeout(copiedTimer));
</script>

<style scoped lang="scss">
.planCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.planHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  > strong {
    margin: 0 auto 0 var(--uiSpace4);
    font-weight: 600;
  }

  .planIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }

  .planChevron {
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.open { transform: rotate(180deg); }
  }
}

.planBody {
  min-width: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &.plain { white-space: pre-wrap; }

  // 计划几乎都带标题：在卡片里收小，不按整页文档显示。
  :deep(:is(h1, h2, h3, h4, h5, h6)) {
    margin-bottom: var(--uiSpace6);
    font-size: var(--uiFontBodySm);
    line-height: 1.5;

    &:not(:first-child) { margin-top: var(--uiSpace16); }
  }

  :deep(h1) { font-size: var(--uiFontTitleSm); }
  :deep(h2) { font-size: var(--uiFontControl); }

  &.clipped {
    max-height: 168px;
    overflow: hidden;
    mask-image: linear-gradient(#000 60%, transparent);
  }
}

.planFoot {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);

  :deep(.planFeedback) { flex: 1 1 200px; }
}

@media (prefers-reduced-motion: reduce) {
  .planHead .planChevron { transition: none; }
}
</style>
