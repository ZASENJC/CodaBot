<template>
  <nodeCard ref="cardView" :label="label" :icon="icon" :displaySerial="card.serial" :colorIndex="manualColor"
    topWidth="max-content" :cardScale="1.25" :cardHeight="144" :running="running" :style="cardStyle" :previewReady="preview"
    @rename="rename" @resized="emit('change')" @error="emit('error', $event)"
    @contextmenu="openMenu" @dblclick.stop="openContent">
    <template #menu>
      <div ref="menu" popover="auto" class="nodeMenu nodrag nopan nowheel" @pointerdown.stop @mousedown.stop
        @dblclick.stop @keydown.stop @contextmenu.prevent @toggle="colorsOpen = false">
        <button @click="renameFromMenu"><icon-pencil />重命名节点</button>
        <button @click="copy"><icon-copy-plus />创建副本</button>
        <button :aria-expanded="colorsOpen" @click="colorsOpen = !colorsOpen"><icon-palette />节点颜色</button>
        <nodeColors v-if="colorsOpen" :effectiveColorIndex="nodeColorIndex(card.serial, manualColor)"
          :manualColorIndex="manualColor" @select="setColor" />
        <button class="removeNode" :disabled="running" @click="remove"><icon-trash />删除节点</button>
      </div>
    </template>
    <template #actions>
      <button class="touchNodeMenu" aria-label="节点操作" @click.stop="openMenu"><icon-dots :size="16" /></button>
      <button title="创建副本" aria-label="创建副本" @click.stop="copy"><icon-copy-plus :size="15" /></button>
      <button title="移除节点" aria-label="移除节点" :disabled="running" @click.stop="remove"><icon-trash :size="15" /></button>
    </template>
    <template #ports>
      <nodePort v-if="hasOutput" id="output" type="source" :position="Position.Right"
        :class="{ connected: outgoing }" title="输出" aria-label="连接到生成节点" />
      <nodePort v-if="generator" id="input" type="target" :position="Position.Left"
        :class="{ connected: incoming }" title="输入" aria-label="输入" />
    </template>
    <template v-if="generator && node.selected && !node.dragging && single" #bottom>
      <slot name="editor" />
    </template>
    <template v-if="node.selected && !node.dragging && single && blob && preview" #top>
      <mediaToolbar :url="asset?.url" :name="asset?.fileName"
        :fullscreenVisible="fullscreenEnabled && !blob.type.startsWith('audio/')" @fullscreen="fullscreen">
        <select v-if="card.outputs.length > 1" class="outputSelect" aria-label="当前输出" :value="outputIndex"
          @change="selectOutput(Number(($event.target as HTMLSelectElement).value))">
          <option v-for="(_, i) in card.outputs" :key="i" :value="i">输出 {{ i + 1 }}</option>
        </select>
      </mediaToolbar>
    </template>
    <template v-if="card.kind === 'text'">
      <textarea v-if="editing" ref="input" class="textEditor nodrag nopan nowheel" v-model="card.params.prompt"
        maxlength="16000" aria-label="文本" @input="emit('edit')" @blur="editing = false"
        @keydown.esc.stop="editing = false" @keydown.stop @dblclick.stop />
      <textContent v-else :empty="!card.params.prompt.trim()" ready @edit="editText">
        <div class="plainText">{{ card.params.prompt }}</div>
      </textContent>
    </template>
    <assetView v-else-if="blob" ref="asset" :blob="blob" :alt="generator ? '生成图片' : '参考图'" :name="generator ? (card.params.title || label) + '-' + (outputIndex + 1) : undefined" />
    <mediaEmpty v-else-if="generator" :audio="card.kind === 'music'" :image="card.kind === 'picture'" />
    <span v-if="card.task?.message" class="taskError" role="alert">{{ card.task.message }}</span>
  </nodeCard>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch, type Component } from "vue";
import { Position, useNode, useVueFlow } from "@vue-flow/core";
import { IconCopyPlus, IconDots, IconPalette, IconPencil, IconTrash } from "@tabler/icons-vue";
import { nodeColorIndex } from "@coda/tokens";
import nodeCard from "@coda/canvas/nodeCard";
import nodePort from "@coda/canvas/nodePort";
import nodeColors from "@coda/canvas/nodeColors";
import textContent from "@coda/canvas/textContent";
import mediaToolbar from "@coda/canvas/mediaToolbar";
import mediaEmpty from "@coda/canvas/mediaEmpty";
import assetView from "./assetView.vue";
import { isGenerator, sourceBlob, type Card } from "./board";

const props = defineProps<{ card: Card; name: string; icon: Component; preview: boolean; single: boolean;
  incoming: boolean; outgoing: boolean }>();
const emit = defineEmits<{ edit: []; change: []; copy: []; remove: []; error: [message: string] }>();
const { node } = useNode();
const flow = useVueFlow();
const label = computed(() => typeof node.label === "string" && node.label || props.name);
const generator = computed(() => isGenerator(props.card.kind));
const running = computed(() => props.card.task?.state === "running");
const blob = computed(() => sourceBlob(props.card));
const hasOutput = computed(() => props.card.kind === "text" || !!blob.value);
// 固定尺寸卡片增加端口时不会触发 ResizeObserver，待端口挂载后重新测量。
watch(hasOutput, () => flow.updateNodeInternals([node.id]), { flush: "post" });
const outputIndex = computed(() => props.card.outputIndex ?? props.card.outputs.length - 1);
const manualColor = computed(() => (node as { colorIndex?: number }).colorIndex);
const cardStyle = computed(() => props.card.kind === "music" ? { width: "min(450px, 88vw)" } : {});
const asset = ref<InstanceType<typeof assetView>>();
const fullscreenEnabled = document.fullscreenEnabled;
const cardView = ref<InstanceType<typeof nodeCard>>();
const menu = ref<HTMLElement>();
const colorsOpen = ref(false);
const editing = ref(false);
const input = ref<HTMLTextAreaElement>();

function openMenu(event: MouseEvent) {
  if (!menu.value || (event.target as Element).closest("input, textarea, [popover]")) return;
  event.preventDefault();
  event.stopPropagation();
  const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
  const x = event.clientX || bounds.left;
  const y = event.clientY || bounds.bottom;
  menu.value.style.left = Math.max(8, Math.min(x, innerWidth - 212)) + "px";
  menu.value.style.top = Math.max(8, Math.min(y, innerHeight - 300)) + "px";
  menu.value.showPopover();
}
function renameFromMenu() {
  menu.value?.hidePopover();
  void cardView.value?.editLabel();
}
function rename(name: string) {
  node.label = name;
  emit("change");
}
function setColor(value?: number) {
  Reflect.set(node, "colorIndex", value);
  menu.value?.hidePopover();
  emit("change");
}
function copy() {
  menu.value?.hidePopover();
  emit("copy");
}
function remove() {
  menu.value?.hidePopover();
  emit("remove");
}
function selectOutput(index: number) {
  props.card.outputIndex = index;
  emit("edit");
}
async function editText() {
  editing.value = true;
  await nextTick();
  input.value?.focus();
}
async function fullscreen() {
  try { await asset.value?.fullscreen(); }
  catch { emit("error", "无法打开全屏预览"); }
}
function openContent() {
  if (props.card.kind === "text") void editText();
  else if (blob.value && !blob.value.type.startsWith("audio/") && fullscreenEnabled) void fullscreen();
  else if (generator.value) flow.addSelectedNodes([node]);
}
</script>

<style scoped lang="scss">
.nodeMenu {
  position: fixed;
  inset: auto;
  width: min(204px, 94vw);
  max-height: min(292px, 90dvh);
  overflow: auto;
  margin: 0;
  padding: 6px;
  border: none;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  box-shadow: var(--uiShadowFloat);
  > button {
    width: 100%;
    padding: 0 10px;
    min-height: 32px;
    justify-content: flex-start;
    font-size: var(--uiFontBodySm);
    border-radius: var(--uiRadiusSm);
    svg { width: 16px; height: 16px; }
    &.removeNode { color: var(--uiDangerText); }
  }
}
.outputSelect {
  max-width: 140px;
  min-height: 32px;
  padding: 0 8px;
  background: transparent;
  font-size: var(--uiFontLabel);
}
.textEditor, .plainText {
  padding: 6px;
  width: 100%;
  min-height: 130px;
  white-space: pre-wrap;
  font: 400 var(--uiFontBodySm)/1.6 var(--uiFontSans);
}
.textEditor { flex: 1; user-select: text; resize: none; background: var(--uiFillSubtle); border-radius: var(--uiRadiusSm); }
.taskError { color: var(--uiDangerText); overflow-wrap: anywhere; max-height: 80px; overflow-y: auto; }
</style>
