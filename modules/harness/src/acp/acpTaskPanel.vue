<template>
  <taskPanel
    :kind="task.kind === 'agent' ? 'subagent' : 'background'"
    :running="isTaskOpen(task)"
    :result="result"
    :prompt="tool && subagentInfoFromTool(tool)?.prompt"
    :command="tool && terminalCommand(tool)"
    :agentId="task.kind === 'agent' ? task.id : undefined"
    :meta="meta"
    :directory="directory" />
</template>

<script setup lang="ts">
// 任务弹窗里的一个子代理或后台任务：内核能单独给输出的（`dsh`）打开时读取、运行中每 2.5 秒重读，其余用启动它的那次调用的输出。
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { AcpTask, AcpToolCall } from "@coda/contracts/harnessAcp";
import taskPanel from "../rows/taskPanel.vue";
import { subagentInfoFromTool, terminalCommand } from "../rows/toolMeta";
import type { AcpSessionStore } from "./acpSession";
import { isTaskOpen } from "./acpTasks";

const props = defineProps<{
  store: AcpSessionStore;
  sessionId: string;
  task: AcpTask;
  /** 启动它的那次调用。 */
  tool?: AcpToolCall;
  meta: readonly string[];
  directory?: string;
}>();

const output = ref("");
const readable = computed(() => props.task.kind === "job" && props.store.features.value.actions.includes("jobOutput"));
const result = computed(() => (props.task.kind === "agent" ? props.task.result : output.value || props.tool?.output || props.task.result));

let alive = true;
async function load() {
  try {
    const found = await props.store.kernelAction(props.sessionId, { action: "jobOutput", id: props.task.id });
    if (alive) output.value = found.output ?? "";
  } catch {
    // 任务已被内核清掉时读不到，照常显示启动它的那次调用的输出。
  }
}

let timer: ReturnType<typeof setInterval> | undefined;
watch(() => isTaskOpen(props.task), open => {
  clearInterval(timer);
  if (!readable.value) return;
  void load();
  if (open) timer = setInterval(() => void load(), 2500);
}, { immediate: true });
onBeforeUnmount(() => {
  alive = false;
  clearInterval(timer);
});
</script>
