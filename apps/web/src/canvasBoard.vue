<template>
  <section class="canvas" aria-label="媒体画布" @dblclick="openAt" @dragover.prevent @drop.prevent="drop">
    <canvasSurface :controller="canvas" :snapToGrid="snap" :onlyRenderVisibleElements="!measuring"
      :defaultViewport="initial.viewport" :isValidConnection="valid"
      @paneClick="menu = undefined"
      @moveStart="menu = undefined" @moveEnd="schedule" @nodeDragStop="commit"
      @init="ready" @nodesInitialized="afterMeasure" @edgeDoubleClick="disconnect">
      <template #node-card="{ id, data }">
        <article class="card" :style="colors(data.serial)">
          <div class="nodeTitle">
            <span class="serial">{{ data.serial }}</span>
            <component :is="icons[data.kind as NodeKind]" :size="16" />
            <strong>{{ names[data.kind as NodeKind] }}</strong>
            <button class="nodrag" aria-label="复制节点" title="复制节点" @click="duplicate(id)"><icon-copy /></button>
            <button class="nodrag" aria-label="删除节点" title="删除节点" :disabled="data.task?.state === 'running'" @click="remove(id)"><icon-x /></button>
          </div>
          <div class="nodeContent" v-if="!distant || measuring">
            <textarea v-if="data.kind === 'text'" class="nodrag nowheel" v-model="data.params.prompt"
              rows="5" maxlength="16000" aria-label="文本" @input="schedule" />
            <assetView v-else-if="data.file || data.image" :blob="data.file ?? data.image" />
            <component v-else-if="generationForm" :is="generationForm" :card="data" :sources="sources(id)" :account="account" :models="models" :loading="loading"
              @edit="schedule" @login="emit('login')" @generate="generate(id, $event)" @recover="track(data, 'recover')" @retry="track(data, 'submit')" />
            <button v-else-if="formFailed" class="nodrag" @click="loadForm">重新加载生成表单</button>
          </div>
          <handle v-if="data.kind === 'text' || sourceBlob(data)" type="source" :position="Position.Right" aria-label="连接到生成节点" />
          <handle v-if="data.kind === 'video' || data.kind === 'music'" type="target" :position="Position.Left" aria-label="输入" />
        </article>
      </template>
    </canvasSurface>
    <div v-if="initialized && !flow.nodes.value.length" class="canvasEmpty">
      <div class="emptyHint"><icon-click :size="24" />双击工作台 自由生成节点</div>
      <div class="emptyActions">
        <button v-for="kind in generators" :key="kind" @click="add(kind)">
          <component :is="icons[kind]" :size="22" />{{ names[kind] }}
        </button>
      </div>
    </div>
    <div class="controls history">
      <button aria-label="撤销" title="撤销" :disabled="!canUndo || active" @click="canvas.run('undo')"><icon-arrow-back-up /></button>
      <button aria-label="重做" title="重做" :disabled="!canRedo || active" @click="canvas.run('redo')"><icon-arrow-forward-up /></button>
    </div>
    <nav class="controls tools" aria-label="添加节点">
      <button v-for="kind in kinds" :key="kind" @click="add(kind)" :title="toolName(kind)">
        <component :is="icons[kind]" />{{ toolName(kind) }}
      </button>
    </nav>
    <div class="controls zoom">
      <button aria-label="整理画布" title="整理画布" :disabled="!canArrange" @click="canvas.run('arrange')"><icon-layout-distribute-horizontal /></button>
      <button aria-label="网格吸附" title="网格吸附" :aria-pressed="snap" @click="snap = !snap"><icon-grid-dots /></button>
      <button aria-label="缩小" title="缩小" @click="canvas.run('zoomOut')"><icon-minus /></button>
      <button title="重置缩放" @click="canvas.setZoom(100)">{{ canvas.zoomPercent.value }}%</button>
      <button aria-label="放大" title="放大" @click="canvas.run('zoomIn')"><icon-plus /></button>
      <button aria-label="适应视图" title="适应视图" @click="canvas.run('fitView')"><icon-maximize /></button>
    </div>
    <div v-if="menu" class="controls menu" :style="{ left: menu.left + 'px', top: menu.top + 'px' }">
      <button v-for="kind in kinds" :key="kind" @click="add(kind, menu?.point)">
        <component :is="icons[kind]" />{{ toolName(kind) }}
      </button>
    </div>
    <input ref="picker" hidden type="file" multiple :accept="accepted" @change="importPicked">
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onScopeDispose, ref, shallowRef, watch } from "vue";
import { useCanvasHost } from "@coda/canvas/host";
import canvasSurface from "@coda/canvas/surface";
import { useHistory } from "@coda/canvas/history";
import { canvasAction } from "@coda/canvas/shortcuts";
import { Handle, Position, useVueFlow,
  type Connection, type Edge, type XYPosition } from "@vue-flow/core";
import { IconMusic, IconMovie, IconPhoto, IconVolume, IconTextSize, IconArrowBackUp, IconArrowForwardUp, IconCopy,
  IconMinus, IconPlus, IconGridDots, IconLayoutDistributeHorizontal, IconMaximize, IconClick, IconX } from "@tabler/icons-vue";
import { nodeColorIndex } from "@coda/tokens";
import type { WebMediaClient } from "./canvasHost";
import { sourceBlob, saveBoard, type Board, type Card, type Graph, type NodeKind } from "./board";
import { referenceFormats, referenceError, referenceKind } from "./references";
import type { Account, Model, Parameters, Task } from "./types";
import { useLayout } from "@coda/canvas/layout";
import assetView from "./assetView.vue";

const props = defineProps<{ initial: Board; ownerKey: string; media?: WebMediaClient; account: Account | null; models: Model[]; loading: boolean; recovered: boolean }>();
const emit = defineEmits<{ login: []; notice: [cause: unknown]; saved: [key: string, revision: number] }>();
const flow = useVueFlow({ id: crypto.randomUUID() });
const generators = ["music", "video"] as const;
const kinds = ["text", "image", ...generators] as const;
const names = { text: "文本", image: "参考图", audio: "参考音频", clip: "参考视频", music: "音乐生成", video: "视频生成" };
const icons = { text: IconTextSize, image: IconPhoto, audio: IconVolume, clip: IconMovie, music: IconMusic, video: IconMovie };
const accepted = Object.values(referenceFormats).flat().join(",");
const toolName = (kind: NodeKind) => kind === "image" ? "参考素材" : names[kind];
const initialized = ref(false);
const snap = ref(false);
const menu = ref<{ left: number; top: number; point: XYPosition }>();
const picker = ref<HTMLInputElement>();
const distant = computed(() => flow.viewport.value.zoom < 0.4);
const active = computed(() => flow.nodes.value.some(node => node.data.task?.state === "running"));
const controller = new AbortController();
const { signal } = controller;
const key = props.ownerKey;
const media = props.media;
let nextSerial = props.initial.nextSerial;
let revision = props.initial.revision;
let selectedPoint: XYPosition | undefined;
let fitAfterMeasure = false;

function afterMeasure() {
  if (!fitAfterMeasure) return;
  fitAfterMeasure = false;
  fit();
}

const generationForm = shallowRef<typeof import("./generationForm.vue")["default"]>();
const formFailed = ref(false);
const measuring = ref(false);
const needsForm = computed(() => flow.nodes.value.some(node => node.data.kind === "music" || node.data.kind === "video"));
let loadingForm: Promise<void> | undefined;
function loadForm() {
  if (generationForm.value || loadingForm) return;
  formFailed.value = false;
  loadingForm = import("./generationForm.vue").then(module => {
    generationForm.value = module.default;
  }).catch(cause => {
    formFailed.value = true;
    if (!signal.aborted) emit("notice", cause);
  }).finally(() => { loadingForm = undefined; });
}
watch(needsForm, needed => { if (needed) loadForm(); });

const layout = useLayout(flow, async (store, layoutSignal) => {
  const { arrangeCanvas } = await import("@coda/canvas/arrangeCanvas");
  layoutSignal?.throwIfAborted();
  if (needsForm.value && !generationForm.value) throw new Error("请先加载生成表单");
  // 整理时临时挂载屏外及缩略节点，按实际内容重新测量，结束后恢复裁剪。
  measuring.value = true;
  try {
    return await arrangeCanvas(store, layoutSignal);
  } finally {
    measuring.value = false;
  }
}, cause => emit("notice", cause));
const canArrange = computed(() => layout.canArrange.value && (!needsForm.value || !!generationForm.value));

function colors(serial: number) {
  const prefix = `--uiNode${nodeColorIndex(serial)}`;
  return {
    "--tint": `var(${prefix}Tint)`, "--tone": `var(${prefix}Text)`,
    "--solid": `var(${prefix}Mid)`, "--selected": `var(${prefix}Selected)`,
  };
}

function graph(): Graph {
  return {
    nodes: flow.nodes.value.map(({ id, position, data }) => ({ id, position: { ...position }, type: "card", data: data as Card })),
    edges: flow.edges.value.map(({ id, source, target }) => ({ id, source, target })),
  };
}

let timer: number | undefined;
let dirty = false;
let writes = 0;
let saving = Promise.resolve();
function schedule() {
  if (!initialized.value || signal.aborted) return;
  dirty = true;
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void flush().catch(cause => emit("notice", cause)), 250);
}

function snapshot(): Board {
  return { ...graph(), nextSerial, revision, viewport: { ...flow.viewport.value } };
}

function flush() {
  window.clearTimeout(timer);
  if (!dirty) return saving;
  dirty = false;
  writes++;
  const state = snapshot();
  saving = saving.catch(() => {}).then(async () => {
    await saveBoard(key, { ...state, revision });
    revision++;
    emit("saved", key, revision);
  }).catch(cause => {
    dirty = true;
    throw cause;
  }).finally(() => { writes--; });
  return saving;
}
const canvas = useCanvasHost({
  flow,
  prepareEdge,
  changed: commit,
  flush,
  savePending: () => { void flush().catch(cause => emit("notice", cause)); },
  history: direction => restore(direction === "undo" ? -1 : 1),
  arrange: () => { if (canArrange.value) void layout.arrange(commit); },
  fit,
});
defineExpose({ flush: canvas.flush, snapshot, hasNodes: () => flow.nodes.value.length > 0 });

const history = useHistory<Graph>();
const { canUndo, canRedo } = history;
function commit() {
  history.commit(graph());
  schedule();
}

function apply(snapshot: Graph) {
  flow.setNodes(snapshot.nodes.map(node => ({ ...node, position: { ...node.position } })));
  flow.setEdges(snapshot.edges.map(edge => ({ ...edge })));
}

function restore(delta: -1 | 1) {
  const snapshot = history.peek(delta);
  if (!snapshot || active.value) return;
  apply(snapshot);
  history.accept(delta, snapshot);
  schedule();
}

async function ready() {
  if (initialized.value) return;
  apply(props.initial);
  await nextTick();
  history.commit(graph());
  initialized.value = true;
  if (props.recovered) schedule();
  for (const node of flow.nodes.value) {
    if (node.data.task?.state === "running") void track(node.data, "resume");
  }
}

function openAt(event: MouseEvent) {
  if (!(event.target as Element).classList.contains("vue-flow__pane")) return;
  const { clientX: x, clientY: y } = event;
  menu.value = {
    left: Math.min(x, innerWidth - 154), top: Math.min(y, innerHeight - 180),
    point: flow.project({ x, y }),
  };
}

function fit() {
  if (flow.nodes.value.length) void flow.fitView({ padding: 0.24, maxZoom: 1 });
  else void flow.setViewport({ x: 0, y: 0, zoom: 1 });
}

function add(kind: NodeKind, point?: XYPosition, file?: File, params?: Parameters) {
  menu.value = undefined;
  if (!initialized.value) return;
  if (kind === "image" && !file) {
    selectedPoint = point;
    return picker.value?.click();
  }
  const center = flow.project({ x: innerWidth / 2, y: innerHeight / 2 });
  const position = point ?? { x: center.x - 144, y: center.y - 115 };
  const existing = flow.nodes.value;
  while (existing.some(node => Math.abs(node.position.x - position.x) < 304 && Math.abs(node.position.y - position.y) < 220)) {
    position.x += 336;
  }
  const data: Card = { kind, serial: nextSerial++, file, params: params ?? { modelId: "", prompt: "" }, outputs: [] };
  flow.addNodes({ id: crypto.randomUUID(), type: "card", data, position });
  commit();
  if (!point && position.x > center.x + innerWidth / (2 * flow.viewport.value.zoom) - 300) fitAfterMeasure = true;
}

function duplicate(id: string) {
  const card = flow.findNode<Card>(id)?.data;
  if (card) add(card.kind, undefined, card.file ?? card.image, { ...card.params });
}

function importFiles(files: File[], point?: XYPosition) {
  for (const file of files) {
    const error = referenceError([file]);
    if (error) {
      emit("notice", error);
      continue;
    }
    const type = referenceKind(file.type);
    const kind = type === "audio" ? "audio" : type === "video" ? "clip" : "image";
    add(kind, point && { ...point }, file);
  }
}
function importPicked() {
  if (!picker.value?.files) return;
  importFiles([...picker.value.files], selectedPoint);
  picker.value.value = "";
}
function drop(event: DragEvent) {
  importFiles(Array.from(event.dataTransfer?.files ?? []), flow.project({ x: event.clientX, y: event.clientY }));
}

function remove(id?: string) {
  const nodes = id ? [id] : flow.getSelectedNodes.value.map(node => node.id);
  const edges = id ? [] : flow.getSelectedEdges.value;
  if (nodes.some(key => flow.findNode(key)?.data.task?.state === "running")) return;
  if (!nodes.length && !edges.length) return;
  flow.removeEdges(edges);
  flow.removeNodes(nodes);
  commit();
}

function disconnect({ edge }: { edge: Edge }) {
  canvas.disconnect(edge.id);
}

function valid(connection: Connection) {
  const { source, target } = connection;
  const from = flow.findNode<Card>(source)?.data;
  const to = flow.findNode<Card>(target)?.data.kind;
  if (!from || source === target || (to !== "music" && to !== "video")) return false;
  if (from.kind === "text") return true;
  const blob = sourceBlob(from);
  return !!blob && (to === "video" || blob.type.startsWith("audio/"));
}

function prepareEdge(connection: Connection) {
  if (!valid(connection)) return;
  if (flow.edges.value.some(edge => edge.source === connection.source && edge.target === connection.target)) return;
  return { ...connection, id: crypto.randomUUID() };
}

const inputs = computed(() => {
  const result = new Map<string, Card[]>();
  for (const edge of flow.edges.value) {
    const card = flow.findNode<Card>(edge.source)?.data;
    if (!card) continue;
    const list = result.get(edge.target) ?? [];
    list.push(card);
    result.set(edge.target, list);
  }
  return result;
});
function sources(id: string) {
  return inputs.value.get(id) ?? [];
}

function update(card: Card, task: Task) {
  if (task.state === "done" || task.state === "failed") card.pending = undefined;
  card.task = task;
  schedule();
}

function generate(id: string, params: Parameters) {
  const card = flow.findNode<Card>(id)?.data;
  if (!media || !card || card.task?.state === "running") return;
  const references = sources(id).filter(item => item.kind !== "text").map(sourceBlob);
  if (references.some(file => !file)) return emit("notice", "请检查已连接的参考素材");
  const error = referenceError(references);
  if (error) return emit("notice", error);
  card.params.modelId = params.modelId;
  card.pending = { requestId: crypto.randomUUID(), params: { ...params }, files: references };
  void track(card, "submit");
}

async function track(card: Card, action: "submit" | "recover" | "resume") {
  if (!media || signal.aborted || (card.kind !== "music" && card.kind !== "video")) return;
  if (action !== "resume" && card.task?.state === "running") return;
  const pending = action === "submit" ? card.pending : undefined;
  const requestId = pending?.requestId ?? card.task?.requestId;
  if (!requestId || (action === "submit" && !pending)) return;
  update(card, { requestId, state: "running" });
  let waitingForSave = !!pending;
  try {
    if (pending) await canvas.flush();
    waitingForSave = false;
    const { task, outputs } = pending
      ? await media.submit({ requestId }, { params: pending.params, files: pending.files, kind: card.kind }, signal)
      : await media.resume({ requestId, recover: action === "recover" }, signal);
    if (signal.aborted || card.task?.requestId !== requestId) return;
    if (outputs.length) {
      card.outputIndex = card.outputs.length;
      card.outputs.push(...outputs);
    }
    update(card, task);
  } catch (cause) {
    if (signal.aborted || card.task?.requestId !== requestId) return;
    update(card, { requestId, state: waitingForSave ? "failed" : "unknown", message: (cause as Error).message });
  }
}

function shortcuts(event: KeyboardEvent) {
  if (event.isComposing || document.querySelector("dialog[open]")) return;
  if (event.key === "Escape") menu.value = undefined;
  if (event.defaultPrevented && event.key.startsWith("Arrow") &&
      (event.target as HTMLElement).matches(".vue-flow__node, .vue-flow__nodesselection-rect")) {
    void nextTick(() => { if (!signal.aborted) commit(); });
    return;
  }
  if ((event.target as HTMLElement).closest("textarea,input,select,[contenteditable=true]")) return;
  const action = event.key === "Delete" ? "delete" : canvasAction(event);
  if (action === "delete") remove();
  else if (!action || !canvas.run(action)) return;
  event.preventDefault();
}

function beforeLeave(event: BeforeUnloadEvent) {
  if (!dirty && writes === 0) return;
  void flush().catch(cause => emit("notice", cause));
  event.preventDefault();
  event.returnValue = true;
}

onMounted(() => {
  window.addEventListener("keydown", shortcuts);
  window.addEventListener("beforeunload", beforeLeave);
});
onScopeDispose(() => {
  controller.abort();
  window.clearTimeout(timer);
  window.removeEventListener("keydown", shortcuts);
  window.removeEventListener("beforeunload", beforeLeave);
});
</script>
