<template>
  <component :is="trajectoryGraph" :steps="cards" :summary="summary">
    <template #stepDetail="{ index }">
      <taskPanel
        v-if="lines[index]"
        kind="subagent"
        :running="isStepBusy(lines[index]!.step)"
        :result="lines[index]!.step.excerpt"
        :prompt="lines[index]!.task"
        :meta="lines[index]!.meta"
        :directory="directory"
        :remoteFiles="remoteFiles"
        :foreign="isForeign(lines[index]!.step.peer)"
        :openLabel="lines[index]!.peer && '打开这个会话'"
        @open="open(lines[index]!.peer!)" />
    </template>
  </component>
</template>

<script setup lang="ts">
// 主会话开始的工作流（`workflowStart`）：各步画成子代理小块，写明内核、模型与状态，点开看结论与任务要求、进入会话（harnessSessionToolkitDesign §7）。
// 中途加的步骤也在这一组里。
import { computed } from "vue";
import { kernelLabels } from "@coda/contracts/harnessKernels";
import type { AcpToolCall } from "@coda/contracts/harnessAcp";
import type { SessionStep, SessionStepStatus } from "@coda/contracts/harnessSessions";
import { useTaskClock } from "../acp/acpTasks";
import { useHost } from "../host";
import taskPanel from "../rows/taskPanel.vue";
import { formatSeconds, formatTokens, type AcpTrajectoryAgent, type AcpTrajectoryStep, type AcpTrajectorySummary } from "../rows/toolMeta";
import { useFlowRecord } from "./flowRecord";
import { checkWords, isStepBusy, kernelMark, stepModel, stepNote, stepOrigin, stepWords } from "./flowSteps";
import { isForeign } from "./sessionLinks";

const props = defineProps<{
  tool: AcpToolCall;
  directory?: string;
  remoteFiles?: boolean;
}>();

const { components: { trajectoryGraph } } = useHost();
const { planned, steps, peerOf, open } = useFlowRecord(() => props.tool, () => props.directory);

const lines = computed(() => steps.value.map(step => ({
  step,
  peer: peerOf(step),
  task: planned.value.find(({ id }) => id === step.id)?.task,
  meta: [
    stepOrigin(step),
    step.files ? `${step.files} 个文件` : "",
    step.tokens ? `${formatTokens(step.tokens)} tokens` : "",
    step.checked && !isStepBusy(step) ? checkWords[step.checked] : "",
  ].filter(Boolean),
})));

const agentStatus: Record<SessionStepStatus, AcpTrajectoryAgent["status"]> = {
  later: "waiting", queued: "waiting", running: "running", checking: "running", review: "done", passed: "done", interrupted: "stopped",
};
const cardStatus: Record<AcpTrajectoryAgent["status"], AcpTrajectoryStep["status"]> = { waiting: "pending", running: "running", done: "done", error: "error", stopped: "interrupted" };

const now = useTaskClock(() => steps.value.some(isStepBusy));
function elapsedOf(step: SessionStep): string | undefined {
  return isStepBusy(step) && step.startedAt ? formatSeconds(Math.max(1, Math.round((now.value - step.startedAt) / 1000)) * 1000) : undefined;
}

const cards = computed<AcpTrajectoryStep[]>(() => steps.value.map(step => {
  const status = agentStatus[step.status];
  const word = stepWords[step.status];
  return {
    key: step.id,
    lane: "delegate",
    kind: "tool",
    status: cardStatus[status],
    label: step.title,
    agent: {
      name: step.title,
      type: stepOrigin(step),
      icon: kernelMark(step.kernel),
      model: stepModel(step) || kernelLabels[step.kernel],
      status,
      // 在跑的看光点就知道，只在检查时说一声
      activity: step.status === "running" ? undefined : step.status === "checking" ? word : stepNote(step) || word,
      result: stepNote(step) || word,
      tokens: step.tokens ? formatTokens(step.tokens) : undefined,
      elapsed: elapsedOf(step),
    },
  };
}));
const summary = computed<AcpTrajectorySummary>(() => ({
  status: steps.value.some(isStepBusy) ? "running" : "done",
  tickerKey: props.tool.toolCallId,
  headline: "工作流",
  toolCount: steps.value.length,
}));
</script>
