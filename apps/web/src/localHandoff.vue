<template>
  <dialog ref="dialog" class="localHandoff" aria-label="在本地 Coda 中打开" @close="controller?.abort()" @click.self="closeIdle">
    <div class="handoffPanel">
      <button class="closeButton" aria-label="关闭" @click="close"><icon-x /></button>
      <div class="route" :data-stage="stage" aria-hidden="true">
        <span class="stop"><icon-vector :size="26" stroke="1.5" /></span>
        <span class="track"><span class="bar" :style="{ transform: `scaleX(${progress})` }" /></span>
        <span class="stop"><img src="/logoMark.svg" alt="" width="30" height="30"><icon-check v-if="stage === 'done'" class="doneMark" :size="14" stroke="3" /></span>
      </div>
      <strong class="handoffName">{{ name }}</strong>
      <span class="handoffStatus" :role="stage === 'failed' ? 'alert' : 'status'">{{ status }}</span>
      <div class="handoffActions">
        <button v-if="stage === 'failed'" class="mainAction" @click="retry">重试</button>
        <a v-else-if="stage === 'waiting'" class="mainAction" :href="link">再次唤起 Coda</a>
        <a v-if="stage === 'waiting' || stage === 'failed'" href="https://codabot.app/#download" target="_blank" rel="noopener">安装或更新 Coda Bot</a>
      </div>
    </div>
  </dialog>
</template>

<script setup lang="ts">
import { computed, onScopeDispose, ref } from "vue";
import { IconCheck, IconVector, IconX } from "@tabler/icons-vue";
import { api, request } from "./api";
import type { Board } from "./board";
import type { Account, Model } from "./types";

type Target = { account: Account; name: string; load: () => Promise<{ board?: Board; models: Model[] }> };
const dialog = ref<HTMLDialogElement>();
const stage = ref<"preparing" | "waiting" | "sending" | "done" | "failed">("preparing");
const name = ref("");
const link = ref("");
const failure = ref("");
const progress = ref(0);
const status = computed(() => ({
  preparing: "正在准备",
  waiting: "请在弹出的 Coda 里确认",
  sending: `正在传给本地 Coda ${Math.floor(progress.value * 100)}%`,
  done: "已交给本地 Coda",
  failed: failure.value,
}[stage.value]));
let target: Target | undefined;
let controller: AbortController | undefined;

// 桌面确认后再开始上传，服务端只把分块转给桌面，不保存画布。
async function send({ account, load, name }: Target, signal: AbortSignal) {
  const { board, models } = await load();
  signal.throwIfAborted();
  if (!board) throw new Error("画布已在另一标签页删除");
  const { projectFiles, packageParts, packageLimit } = await import("./projectPackage");
  const files = projectFiles(board, models);
  const total = files.reduce((sum, file) => sum + file.data.size, 0);
  if (total > packageLimit) throw new Error("画布素材合计超过 500 MB，请移除部分素材后再试");
  const { ticket, partSize } = await api<{ ticket: string; partSize: number }>("handoff/create", account, {}, signal);
  const source = `${location.origin}/api/handoff/package?ticket=${ticket}`;
  link.value = "coda://canvas?" + new URLSearchParams({ url: source, name });
  stage.value = "waiting";
  location.assign(link.value);
  while (!(await api<{ ready: boolean }>("handoff/wait", account, { ticket }, signal)).ready);
  stage.value = "sending";
  let sent = 0;
  let index = 0;
  for await (const { data, last } of packageParts(files, partSize)) {
    const query = new URLSearchParams({ ticket, index: String(index++), last: String(last) });
    await request(`handoff/part?${query}`, account, data, signal);
    sent += data.size;
    progress.value = last ? 1 : Math.min(1, sent / total);
  }
  stage.value = "done";
}

async function run() {
  if (!target) return;
  controller?.abort();
  const { signal } = controller = new AbortController();
  stage.value = "preparing";
  progress.value = 0;
  try {
    await send(target, signal);
  } catch (cause) {
    if (signal.aborted) return;
    // 断网和超时的报错是浏览器的英文原文，换成能看懂的说明。
    const broken = !(cause instanceof Error) || cause instanceof TypeError || cause instanceof DOMException;
    failure.value = broken ? "连接中断，没有交给本地 Coda" : cause.message;
    stage.value = "failed";
  }
}

function start(next: Target) {
  target = next;
  name.value = next.name;
  dialog.value?.showModal();
  return run();
}
function retry() { void run(); }
function close() { dialog.value?.close(); }
// 交接途中误点外面不取消。
function closeIdle() { if (stage.value === "done" || stage.value === "failed") close(); }
onScopeDispose(() => controller?.abort());
defineExpose({ start, close });
</script>

<style scoped lang="scss">
.handoffPanel {
  position: relative;
  display: grid;
  justify-items: center;
  gap: 6px;
  width: min(345px, 86vw);
  padding: 34px 20px 20px;
  text-align: center;

  .closeButton { position: absolute; top: 10px; right: 10px; }
  .handoffName { max-width: 100%; margin-top: 14px; overflow: hidden; font-size: var(--uiFontTitle); text-overflow: ellipsis; white-space: nowrap; }
  .handoffStatus { color: var(--uiTextSecondary); font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }

  .route {
    display: flex;
    align-items: center;
    gap: 10px;

    .stop {
      position: relative;
      display: grid;
      place-items: center;
      width: 60px;
      height: 60px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
    }

    .track {
      position: relative;
      width: 84px;
      height: 4px;
      overflow: hidden;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
    }

    .bar {
      position: absolute;
      inset: 0;
      border-radius: inherit;
      background: var(--uiBrand);
      transform-origin: left;
      transition: transform var(--uiDurationBase) var(--uiEaseStandard);
    }

    .doneMark {
      position: absolute;
      right: -5px;
      bottom: -5px;
      box-sizing: content-box;
      padding: 3px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiSuccessTint);
      color: var(--uiSuccessIcon);
    }

    // 还没有进度可报时，用来回移动的短条表示正在等待。
    &[data-stage="preparing"] .bar, &[data-stage="waiting"] .bar {
      transform: none !important;
      width: 40%;
      animation: handoffWait 1.6s var(--uiEaseStandard) infinite alternate;
    }
    &[data-stage="failed"] .bar { background: var(--uiDangerIcon); }
  }

  .handoffActions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 12px;
    a, button { min-height: 36px; padding: 0 16px; text-decoration: none; }
    .mainAction { background: var(--uiInkFill); color: var(--uiTextOnInk); &:hover { background: var(--uiInkFillPressed); } }
    &:empty { display: none; }
  }
}

@keyframes handoffWait {
  from { left: 0; }
  to { left: 60%; }
}
@media (prefers-reduced-motion: reduce) {
  .handoffPanel .route .bar { animation: none !important; transition: none; }
}
</style>
