<template>
  <div ref="rootRef" class="acpSubagent">
    <div v-if="error" class="acpSubagentNote error">
      <span>{{ error }}</span>
      <button type="button" class="acpSubagentRetry" aria-label="重新读取" title="重新读取" :disabled="loading" @click="load">
        <icon-refresh :size="14" aria-hidden="true" />
      </button>
    </div>
    <div v-else-if="!loaded" class="acpSubagentNote">
      <component :is="spinnerIcon" :size="13" />
      <span>正在读取…</span>
    </div>
    <p v-else-if="!shown.length" class="acpSubagentNote">还没有记录</p>
    <messageRows
      v-else
      :messages="shown"
      :busy="Boolean(running)"
      :directory="directory"
      :capabilities="{ userCopy: true, assistantCopy: true }" />
  </div>
</template>

<script setup lang="ts">
// 本机 `dsh` / `codex` 子代理自己的对话：点开子代理或打开任务详情时读取，与主会话同一套行组件显示；
// 运行中每 2.5 秒重读，停在末尾时跟着最新一步滚动。
import { computed, nextTick, onBeforeUnmount, provide, ref, shallowRef, watch } from "vue";
import { IconRefresh } from "@tabler/icons-vue";
import type { AcpMessage } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { kernelRowSlotKey } from "../rows/kernelRowSlot";
import messageRows from "../rows/messageRows.vue";
import type { AcpSessionStore } from "./acpSession";

const props = defineProps<{
  store: AcpSessionStore;
  sessionId: string;
  agentId: string;
  directory?: string;
  running?: boolean;
  /** 指令另有一栏：开头那条委派指令不再重复。 */
  hidePrompt?: boolean;
}>();
const { components: { spinnerIcon } } = useHost();

// 子代理的提示与计划只看：重试、放行与决定都属于主会话。
provide(kernelRowSlotKey, { noticeAction: () => undefined, planPending: () => false, decidePlan: async () => false });

const messages = shallowRef<AcpMessage[]>([]);
const loaded = ref(false);
const loading = ref(false);
const error = ref("");
const shown = computed(() => (props.hidePrompt && messages.value[0]?.role === "user" ? messages.value.slice(1) : messages.value));

let serial = 0;
async function load() {
  const current = ++serial;
  loading.value = true;
  try {
    const result = await props.store.kernelAction(props.sessionId, { action: "agentMessages", id: props.agentId });
    if (current !== serial) return;
    // 记录只增不改：没变的几条沿用原对象，不重新渲染。
    messages.value = (result.messages ?? []).map((message, index) => {
      const next = { ...message, id: `${props.agentId}:${index}` };
      const known = messages.value[index];
      return known && JSON.stringify(known) === JSON.stringify(next) ? known : next;
    });
    loaded.value = true;
    error.value = "";
  } catch (reason) {
    if (current === serial && !messages.value.length) error.value = reason instanceof Error ? reason.message : "读取失败";
  } finally {
    if (current === serial) loading.value = false;
  }
}

const rootRef = ref<HTMLElement>();
watch(shown, () => {
  const el = rootRef.value;
  if (!el || !props.running || el.scrollHeight - el.scrollTop - el.clientHeight > 32) return;
  void nextTick(() => { el.scrollTop = el.scrollHeight; });
});

let timer: ReturnType<typeof setInterval> | undefined;
watch(() => props.agentId, () => {
  messages.value = [];
  loaded.value = false;
  error.value = "";
});
watch(
  () => [props.agentId, Boolean(props.running)] as const,
  ([, running]) => {
    clearInterval(timer);
    void load();
    if (running) timer = setInterval(() => { if (!loading.value) void load(); }, 2500);
  },
  { immediate: true },
);
onBeforeUnmount(() => {
  serial += 1;
  clearInterval(timer);
});
</script>

<style lang="scss" scoped>
.acpSubagent {
  --rowGap: var(--uiSpace12);

  display: flex;
  flex-direction: column;
  gap: var(--rowGap);
  min-width: 0;

  // 末条消息的时间行伸进列表间距里，留出位置免得被裁掉。
  &:has(> .convMsg) { padding-bottom: var(--rowGap); }
}

.acpSubagentNote {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  &.error { color: var(--uiDangerText); }
}

.acpSubagentRetry {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillDefault); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}
</style>
