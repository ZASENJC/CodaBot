<template>
  <div class="flowNextRow">
    <!-- 整行都能点开；标题与箭头各是一个按钮，键盘也能用 -->
    <div class="nextHead" :class="{ foldable: written.length }" data-quote-skip="1" @click="written.length && emit('toggle')">
      <span v-for="group in groups" :key="group.word" class="nextGroup">
        <span class="nextMark" :data-status="waits ? 'running' : undefined" aria-hidden="true"><component :is="group.icon" :size="15" /></span>
        <span class="nextWord">{{ group.word }}</span>
        <sessionTitle v-for="item in group.items" :key="item.id" :title="item.title" :kernel="item.kernel" :peer="item.peer" :hint="item.hint" />
      </span>
      <span v-if="round" class="rowState">第 {{ round }} 轮</span>
      <button v-if="written.length" type="button" class="nextToggle" :aria-expanded="Boolean(open)" aria-label="这次安排的全文" @click.stop="emit('toggle')">
        <icon-chevron-right class="rowChevron" :class="{ open }" :size="14" aria-hidden="true" />
      </button>
    </div>
    <div v-if="open && written.length" class="nextDetail">
      <template v-for="item in written" :key="item.id">
        <!-- 只安排了一步时，上面那一行已经写明是谁 -->
        <div v-if="several" class="nextCaption" data-quote-skip="1"><component :is="item.icon" :size="14" aria-hidden="true" />{{ item.title }}</div>
        <letterBody :notice="{ detail: item.text }" :label="`${item.word}「${item.title}」`" :directory="directory" :remoteFiles="remoteFiles" />
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
// 主会话看完结论后的安排（`workflowNext`）：退回谁、开始谁、加了谁，或结束；点开看退回的理由、新步骤的要求与总结（harnessSessionToolkitDesign §7）。
import { computed, type Component } from "vue";
import { IconArrowBackUp, IconChevronRight, IconFlagCheck, IconPlayerPlay, IconPlus } from "@tabler/icons-vue";
import type { AcpToolCall } from "@coda/contracts/harnessAcp";
import type { SessionPeer } from "@coda/contracts/harnessSessions";
import letterBody from "../rows/letterBody.vue";
import { plannedSteps, sentSteps, useFlowRecord } from "./flowRecord";
import { stepOrigin } from "./flowSteps";
import sessionTitle from "./sessionTitle.vue";

const props = defineProps<{
  tool: AcpToolCall;
  open?: boolean;
  directory?: string;
  remoteFiles?: boolean;
}>();
const emit = defineEmits<{ toggle: [] }>();

type NextItem = { id: string; title: string; kernel?: string; peer?: SessionPeer; hint?: string; text?: string };

const { call, calls, flow, planned, steps, peerOf } = useFlowRecord(() => props.tool, () => props.directory);
/** 还没有结果：多半在等主人确认新加的步骤。 */
const waits = computed(() => !call.value?.result);
const round = computed(() => (call.value?.args.finish === undefined && typeof call.value?.result?.round === "number" ? call.value.result.round : 0));

/** 这次之前就派过活的步骤，再派就是退回；只读步骤是重新跑一遍，仍算开始。 */
const begun = computed(() => {
  const earlier = calls.value.slice(0, calls.value.findIndex(({ id }) => id === call.value?.id));
  return new Set(earlier.flatMap(item => [...plannedSteps(item).filter(({ later }) => !later), ...sentSteps(item)].map(({ id }) => id)));
});

function itemOf(id: string, text?: string): NextItem {
  const step = steps.value.find(item => item.id === id);
  if (step) return { id, text, title: step.title, kernel: step.kernel, peer: peerOf(step), hint: stepOrigin(step) };
  return { id, text, title: planned.value.find(item => item.id === id)?.title ?? id };
}

const groups = computed(() => {
  if (!call.value) return [];
  const sent = sentSteps(call.value);
  const added = plannedSteps(call.value);
  const { finish } = call.value.args;
  // 更早的安排没有载入时分不清，按退回算
  const first = (id: string) => planned.value.some(item => item.id === id && (item.readOnly || (item.later && !begun.value.has(id))));
  const list: Array<{ word: string; icon: Component; items: NextItem[] }> = [
    { word: "退回", icon: IconArrowBackUp, items: sent.filter(({ id }) => !first(id)).map(({ id, message }) => itemOf(id, message)) },
    {
      word: "开始",
      icon: IconPlayerPlay,
      items: [
        ...sent.filter(({ id }) => first(id)).map(({ id, message }) => itemOf(id, message ?? planned.value.find(item => item.id === id)?.task)),
        ...added.filter(({ later }) => !later).map(({ id, task }) => itemOf(id, task)),
      ],
    },
    { word: "加入", icon: IconPlus, items: added.filter(({ later }) => later).map(({ id, task }) => itemOf(id, task)) },
  ];
  if (typeof finish === "string") {
    const title = flow.value?.title ?? calls.value.find(({ starts }) => starts)?.args.title;
    list.push({ word: "结束", icon: IconFlagCheck, items: [{ id: "finish", title: typeof title === "string" ? title : "工作流", text: finish }] });
  }
  return list.filter(({ items }) => items.length);
});
const several = computed(() => groups.value.flatMap(({ items }) => items).length > 1);
/** 点开能看的：退回的理由、步骤的要求或总结。 */
const written = computed(() => groups.value.flatMap(({ word, icon, items }) => items.filter(({ text }) => text).map(item => ({ ...item, word, icon }))));
</script>

<style scoped lang="scss">
@use "../rows/dockStyle" as dock;
@use "../rows/rowStyle" as *;

.flowNextRow {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

// 步骤多时换行，不把标题挤没。
.nextHead {
  @include loneRow;
  flex-wrap: wrap;
  row-gap: var(--uiSpace2);

  &:not(.foldable) { cursor: default; }
}

.nextGroup {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  max-width: 100%;

  .nextMark { @include dock.mark; }

  .nextWord {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }
}

.nextToggle { @include rowToggle; }
.nextDetail { @include loneDetail; }
.nextCaption { @include loneCaption; }
</style>
