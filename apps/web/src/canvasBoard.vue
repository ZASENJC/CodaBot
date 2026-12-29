<template>
  <section class="canvas" aria-label="媒体画布" @dblclick="openAt" @dragover.prevent @drop.prevent="drop">
    <vue-flow
      :id="flow.id" :minZoom="0.2" :maxZoom="8" :snapToGrid="snap" :snapGrid="[16, 16]"
      :connectionMode="ConnectionMode.Strict" :selectionMode="SelectionMode.Partial"
      :onlyRenderVisibleElements="true" :selectNodesOnDrag="false" :elevateNodesOnSelect="true"
      :zoomOnDoubleClick="false" :deleteKeyCode="null" :defaultViewport="initial.viewport"
      :isValidConnection="valid" @connect="connect" @paneClick="menu = undefined"
      @moveStart="menu = undefined" @moveEnd="schedule" @nodeDragStop="commit"
      @init="ready" @nodesInitialized="afterMeasure" @edgeDoubleClick="disconnect($event.edge)">
      <background :gap="20" :size="1" color="var(--uiCanvasDot)" />
      <template #node-card="{ id, data }">
        <article class="card" :style="colors(data.serial)">
          <div class="nodeTitle">
            <span class="serial">{{ data.serial }}</span>
            <component :is="icons[data.kind as NodeKind]" :size="16" />
            <strong>{{ names[data.kind as NodeKind] }}</strong>
            <button class="nodrag" aria-label="复制节点" title="复制节点" @click="duplicate(id)"><icon-copy /></button>
            <button class="nodrag" aria-label="删除节点" title="删除节点" :disabled="data.task?.state === 'running'" @click="remove(id)"><icon-x /></button>
          </div>
          <div class="nodeContent" v-if="!distant">
            <textarea v-if="data.kind === 'text'" class="nodrag nowheel" v-model="data.params.prompt"
              rows="5" maxlength="16000" aria-label="文本" @input="schedule" />
            <assetView v-else-if="data.file || data.image" :blob="data.file ?? data.image" />
            <generationForm v-else :card="data" :sources="sources(id)" :account="account" :models="models" :loading="loading"
              @edit="schedule" @login="emit('login')" @generate="generate(id, $event)" @recover="follow(data, true)" @retry="send(data)" />
          </div>
          <handle v-if="data.kind === 'text' || sourceBlob(data)" type="source" :position="Position.Right" aria-label="连接到生成节点" />
          <handle v-if="data.kind === 'video' || data.kind === 'music'" type="target" :position="Position.Left" aria-label="输入" />
        </article>
      </template>
    </vue-flow>
    <div v-if="initialized && !flow.nodes.value.length" class="canvasEmpty">
      <div class="emptyHint"><icon-click :size="24" />双击工作台 自由生成节点</div>
      <div class="emptyActions">
        <button v-for="kind in generators" :key="kind" @click="add(kind)">
          <component :is="icons[kind]" :size="22" />{{ names[kind] }}
        </button>
      </div>
    </div>
    <div class="controls history">
      <button aria-label="撤销" title="撤销" :disabled="cursor <= 0 || active" @click="restore(-1)"><icon-arrow-back-up /></button>
      <button aria-label="重做" title="重做" :disabled="cursor >= snapshots.length - 1 || active" @click="restore(1)"><icon-arrow-forward-up /></button>
    </div>
    <nav class="controls tools" aria-label="添加节点">
      <button v-for="kind in kinds" :key="kind" @click="add(kind)" :title="toolName(kind)">
        <component :is="icons[kind]" />{{ toolName(kind) }}
      </button>
    </nav>
    <div class="controls zoom">
      <button aria-label="整理画布" title="整理画布" :disabled="!flow.nodes.value.length" @click="arrange"><icon-layout-distribute-horizontal /></button>
      <button aria-label="网格吸附" title="网格吸附" :aria-pressed="snap" @click="snap = !snap"><icon-grid-dots /></button>
      <button aria-label="缩小" title="缩小" @click="flow.zoomOut()"><icon-minus /></button>
      <button title="重置缩放" @click="flow.zoomTo(1)">{{ Math.round(flow.viewport.value.zoom * 100) }}%</button>
      <button aria-label="放大" title="放大" @click="flow.zoomIn()"><icon-plus /></button>
      <button aria-label="适应视图" title="适应视图" @click="fit"><icon-maximize /></button>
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
import { computed, nextTick, onMounted, onScopeDispose, ref, shallowRef } from "vue";
import { Background } from "@vue-flow/background";
import { ConnectionMode, Handle, Position, SelectionMode, VueFlow, useVueFlow,
  type Connection, type Edge, type XYPosition } from "@vue-flow/core";
import { IconMusic, IconMovie, IconPhoto, IconVolume, IconTextSize, IconArrowBackUp, IconArrowForwardUp, IconCopy,
  IconMinus, IconPlus, IconGridDots, IconLayoutDistributeHorizontal, IconMaximize, IconClick, IconX } from "@tabler/icons-vue";
import { defaultCanvasShortcuts, shortcutMatches } from "@coda/contracts/canvasShortcuts";
import { nodeColorIndex } from "@coda/tokens";
import { api, ApiError, request } from "./api";
import { sourceBlob, saveBoard, type Board, type Card, type Graph, type NodeKind } from "./board";
import { referenceFormats, referenceError, referenceKind } from "./references";
import type { Account, Model, Parameters, Task } from "./types";
import generationForm from "./generationForm.vue";
import assetView from "./assetView.vue";

const props = defineProps<{ initial: Board; ownerKey: string; account: Account | null; models: Model[]; loading: boolean; recovered: boolean }>();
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
const account = props.account;
let nextSerial = props.initial.nextSerial;
let revision = props.initial.revision;
let selectedPoint: XYPosition | undefined;
let fitAfterMeasure = false;

function afterMeasure() {
  if (!fitAfterMeasure) return;
  fitAfterMeasure = false;
  fit();
}

async function arrange() {
  try {
    const { arrangeCanvas } = await import("./arrangeCanvas");
    await arrangeCanvas(flow, signal);
    commit();
  } catch (cause) {
    if (!signal.aborted) emit("notice", cause);
  }
}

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
defineExpose({ flush, snapshot, hasNodes: () => flow.nodes.value.length > 0 });

const snapshots = shallowRef<Graph[]>([]);
const cursor = ref(-1);
function commit() {
  const next = graph();
  // 沿用 Work 的 100 步结构历史，媒体和草稿由节点持有。
  snapshots.value = [...snapshots.value.slice(0, cursor.value + 1), next].slice(-101);
  cursor.value = snapshots.value.length - 1;
  schedule();
}

function apply(snapshot: Graph) {
  flow.setNodes(snapshot.nodes.map(node => ({ ...node, position: { ...node.position } })));
  flow.setEdges(snapshot.edges.map(edge => ({ ...edge })));
}

function restore(delta: number) {
  const snapshot = snapshots.value[cursor.value + delta];
  if (!snapshot || active.value) return;
  cursor.value += delta;
  apply(snapshot);
  schedule();
}

async function ready() {
  if (initialized.value) return;
  apply(props.initial);
  await nextTick();
  snapshots.value = [graph()];
  cursor.value = 0;
  initialized.value = true;
  if (props.recovered) schedule();
  for (const node of flow.nodes.value) {
    if (node.data.task?.state === "running") void follow(node.data);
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

function disconnect(edge: Edge) {
  flow.removeEdges([edge]);
  commit();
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

function connect(connection: Connection) {
  if (!valid(connection)) return;
  if (flow.edges.value.some(edge => edge.source === connection.source && edge.target === connection.target)) return;
  flow.addEdges([{ ...connection, id: crypto.randomUUID() }]);
  commit();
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
  if (!account || !card || card.task?.state === "running") return;
  const references = sources(id).filter(item => item.kind !== "text").map(sourceBlob);
  if (references.some(file => !file)) return emit("notice", "请检查已连接的参考素材");
  const error = referenceError(references);
  if (error) return emit("notice", error);
  card.params.modelId = params.modelId;
  card.pending = { requestId: crypto.randomUUID(), params: { ...params }, files: references };
  void send(card);
}

async function send(card: Card) {
  if (!account || !card.pending || card.task?.state === "running") return;
  const { requestId, params, files: references } = card.pending;
  update(card, { requestId, state: "running" });
  let submitted = false;
  try {
    const payload = { requestId, params, kind: card.kind };
    let body: FormData | typeof payload = payload;
    if (references.length) {
      body = new FormData();
      body.append("payload", JSON.stringify(payload));
      for (const blob of references) body.append("reference", blob, "reference");
    }
    await flush();
    signal.throwIfAborted();
    submitted = true;
    const task = await api<Task>("media/generate", account, body, signal);
    update(card, task);
    await follow(card);
  } catch (cause) {
    if (signal.aborted) return;
    const rejected = !submitted || (cause instanceof ApiError && [400, 401, 403, 413, 429].includes(cause.status));
    update(card, { requestId, state: rejected ? "failed" : "unknown", message: (cause as Error).message });
  }
}

async function follow(card: Card, recover = false) {
  if (!card.task || !account || signal.aborted) return;
  const { requestId } = card.task;
  update(card, { requestId, state: "running" });
  try {
    while (!signal.aborted) {
      const task = await api<Task>("media/status", account, { requestId, recover }, signal);
      recover = false;
      if (task.state === "done") {
        const outputs: Blob[] = [];
        for (let index = 0; index < (task.count ?? 0); index++) {
          const response = await request("media/asset", account, { requestId, index }, signal);
          outputs.push(await response.blob());
        }
        card.outputIndex = card.outputs.length;
        card.outputs.push(...outputs);
        update(card, task);
        return;
      }
      if (task.state !== "running") return update(card, task);
      await new Promise(resolve => window.setTimeout(resolve, document.hidden ? 12000 : 3000));
    }
  } catch (cause) {
    if (!signal.aborted) update(card, { requestId, state: "unknown", message: (cause as Error).message });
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
  const matches = (action: keyof typeof defaultCanvasShortcuts) => shortcutMatches(event, defaultCanvasShortcuts[action]);
  if (matches("undo")) restore(-1);
  else if (matches("redo")) restore(1);
  else if (matches("zoomIn")) void flow.zoomIn();
  else if (matches("zoomOut")) void flow.zoomOut();
  else if (matches("fitView")) fit();
  else if (matches("arrange")) void arrange();
  else if (event.key === "Delete" || matches("delete")) remove();
  else return;
  event.preventDefault();
}

function beforeLeave(event: BeforeUnloadEvent) {
  if (!dirty && writes === 0) return;
  void flush().catch(cause => emit("notice", cause));
  event.preventDefault();
  event.returnValue = true;
}

function saveOnHide() {
  if (document.hidden) void flush().catch(cause => emit("notice", cause));
}

onMounted(() => {
  window.addEventListener("keydown", shortcuts);
  window.addEventListener("beforeunload", beforeLeave);
  document.addEventListener("visibilitychange", saveOnHide);
});
onScopeDispose(() => {
  controller.abort();
  window.clearTimeout(timer);
  window.removeEventListener("keydown", shortcuts);
  window.removeEventListener("beforeunload", beforeLeave);
  document.removeEventListener("visibilitychange", saveOnHide);
});
</script>
