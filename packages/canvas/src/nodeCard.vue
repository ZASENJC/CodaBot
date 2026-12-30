<template>
  <div ref="skeletonElement" v-bind="$attrs" class="nodeSkeleton"
    :class="{ documentNode, selected: node.selected, resizing: !!resize, running }" :style="skeletonStyle">
    <slot name="menu" />
    <div
      v-if="$slots.top && !readOnly && (documentNode || !resize)"
      class="floatingSlot topSlot nodrag nopan nowheel"
      :style="{ width: typeof topWidth === 'number' ? `${topWidth}px` : topWidth }"
      @pointerdown.stop
      @mousedown.stop
      @dblclick.stop
      @keydown.stop
      @contextmenu.stop>
      <slot name="top" />
    </div>
    <div
      v-if="$slots.bottom && !readOnly && (documentNode || !resize)"
      class="floatingSlot bottomSlot nodrag nopan nowheel"
      :style="{ width: typeof bottomWidth === 'number' ? `${bottomWidth}px` : bottomWidth }"
      @pointerdown.stop
      @mousedown.stop
      @dblclick.stop
      @keydown.stop
      @contextmenu.stop>
      <slot name="bottom" />
    </div>
    <div v-show="!documentNode" class="titleBar">
      <span class="serialBadge" :aria-label="`节点编号 #${displaySerial}`">#{{ displaySerial }}</span>
      <component :is="icon" v-if="icon" class="titleIcon" :size="16" :stroke="1.75" aria-hidden="true" />
      <input
        v-if="editingLabel && !readOnly"
        ref="labelInput"
        v-model="labelDraft"
        class="labelInput nodrag nopan"
        aria-label="节点名称"
        @pointerdown.stop
        @mousedown.stop
        @dblclick.stop
        @keydown.stop
        @keydown.enter="confirmLabel"
        @keydown.esc.prevent="editingLabel = false"
        @blur="saveLabel" />
      <span
        v-else
        class="labelText"
        :tabindex="readOnly ? undefined : 0"
        :title="readOnly ? label : `${label}（双击编辑名称）`"
        @dblclick="!readOnly && ($event.stopPropagation(), editLabel())"
        @keydown.enter.stop.prevent="editLabel">
        {{ label }}
      </span>
      <div v-if="!readOnly" class="nodeActions nodrag nopan" @pointerdown.stop @mousedown.stop @dblclick.stop>
        <slot name="actions" />
      </div>
    </div>
    <div class="cardContainer">
      <div class="contentCard" :class="{ selected: node.selected }" :style="{ minHeight: cardHeight + 'px' }">
        <div class="contentBody">
          <div v-if="running" class="runningTrack" role="progressbar" aria-label="节点运行中">
            <span class="runningBar" aria-hidden="true" />
          </div>
          <div v-if="loading" class="loadingContent" role="status" aria-label="节点加载中">
            <slot name="loading" />
          </div>
          <div v-else-if="previewReady || documentNode" class="nodeBodySlot">
            <slot />
          </div>
        </div>
      </div>
      <button
        v-for="corner in readOnly || documentNode ? [] : resizeHandles"
        :key="corner.name"
        class="resizeHandle nodrag nopan"
        :class="[corner.kind, corner.name]"
        type="button"
        :aria-label="`调整节点${corner.label}`"
        @pointerdown.stop.prevent="startResize($event, corner)"
        @pointermove.stop="moveResize"
        @pointerup.stop="finishResize"
        @pointercancel="finishResize"
        @lostpointercapture="finishResize"
        @mousedown.stop
        @click.stop
        @dblclick.stop />
      <slot name="ports" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, inject, nextTick, onScopeDispose, ref, shallowRef, watch, type Component } from "vue";
import { useNode, useVueFlow } from "@vue-flow/core";
import { nodeColorIndex } from "@coda/tokens";

defineOptions({ inheritAttrs: false });
const props = withDefaults(defineProps<{
  displaySerial: number;
  colorIndex?: number;
  label: string;
  icon?: Component;
  cardScale: number;
  cardHeight: number;
  documentNode?: boolean;
  running?: boolean;
  loading?: boolean;
  readOnly?: boolean;
  previewReady?: boolean;
  topWidth?: number | string;
  bottomWidth?: number | string;
}>(), { previewReady: true });
const emit = defineEmits<{ rename: [label: string]; resized: []; error: [message: string] }>();
const { id: nodeId, node } = useNode();
const { snapGrid, viewport, findNode, updateNode, updateNodeInternals } = useVueFlow();
const skeletonElement = ref<HTMLElement>();
const effectiveColorIndex = computed(() => nodeColorIndex(props.displaySerial, props.colorIndex));
const batchHistory = inject<((action: () => Promise<void>) => Promise<void>) | undefined>("batchCanvasHistory", undefined);
const resizeHandles = [
  { name: "top", label: "上边框", kind: "resizeEdge", x: 0, y: -1 },
  { name: "right", label: "右边框", kind: "resizeEdge", x: 1, y: 0 },
  { name: "bottom", label: "下边框", kind: "resizeEdge", x: 0, y: 1 },
  { name: "left", label: "左边框", kind: "resizeEdge", x: -1, y: 0 },
  { name: "topLeft", label: "左上角", kind: "resizeCorner", x: -1, y: -1 },
  { name: "topRight", label: "右上角", kind: "resizeCorner", x: 1, y: -1 },
  { name: "bottomLeft", label: "左下角", kind: "resizeCorner", x: -1, y: 1 },
  { name: "bottomRight", label: "右下角", kind: "resizeCorner", x: 1, y: 1 },
] as const;
type ResizeHandle = typeof resizeHandles[number];
const resize = shallowRef<{
  node: typeof node;
  corner: ResizeHandle;
  element: HTMLElement;
  pointerId: number;
  clientX: number;
  clientY: number;
  position: { x: number; y: number };
  width: number;
  height: number;
  changed: boolean;
  resolve: () => void;
}>();
const nodeStyle = computed(() => (typeof node.style === "function" ? node.style(node) : node.style) ?? {});
const skeletonStyle = computed(() => {
  const colorVars = {
    "--uiNodeTint": `var(--uiNode${effectiveColorIndex.value}Tint)`,
    "--uiNodeText": `var(--uiNode${effectiveColorIndex.value}Text)`,
    "--uiNodeMid": `var(--uiNode${effectiveColorIndex.value}Mid)`,
    "--uiNodeSelected": `var(--uiNode${effectiveColorIndex.value}Selected)`,
    "--nodeCardScale": props.cardScale,
  };
  if (props.documentNode) return colorVars;
  return {
    ...colorVars,
    ...(nodeStyle.value.width ? { width: "100%" } : {}),
    ...(nodeStyle.value.height ? { height: "100%", "--nodeMediaMaxHeight": "none" }
      : props.cardScale !== 1 ? { "--nodeMediaMaxHeight": `${240 * props.cardScale}px` } : {}),
  };
});
function startResize(event: PointerEvent, corner: ResizeHandle) {
  if (props.readOnly || props.documentNode || event.button !== 0 || resize.value) return;
  if (findNode(nodeId) !== node) return;
  const action = () => new Promise<void>(resolve => {
    if (props.readOnly || props.documentNode) return resolve();
    const element = event.currentTarget as HTMLElement;
    const host = skeletonElement.value;
    resize.value = {
      node, corner, element, pointerId: event.pointerId, changed: false,
      clientX: event.clientX, clientY: event.clientY,
      position: { ...node.position },
      width: node.dimensions.width || host?.offsetWidth || 224,
      height: node.dimensions.height || host?.offsetHeight || 36 + props.cardHeight,
      resolve,
    };
    node.resizing = true;
    element.setPointerCapture(event.pointerId);
  });
  void (batchHistory ? batchHistory(action) : action()).catch(error => {
    finishResize();
    emit("error", error instanceof Error ? error.message : "节点缩放失败");
  });
}

function moveResize(event: PointerEvent) {
  if (props.readOnly || props.documentNode) return finishResize();
  const state = resize.value;
  if (!state || event.pointerId !== state.pointerId) return;
  if (findNode(nodeId) !== state.node) return finishResize();
  const [gridX = 16, gridY = 16] = snapGrid.value;
  const zoom = viewport.value.zoom || 1;
  const deltaX = (event.clientX - state.clientX) / zoom;
  const deltaY = (event.clientY - state.clientY) / zoom;
  if (!state.changed && !deltaX && !deltaY) return;
  const minWidth = Math.ceil(160 / gridX) * gridX;
  const minHeight = Math.ceil((36 + props.cardHeight) / gridY) * gridY;
  const width = state.corner.x === 0
    ? Math.max(minWidth, Math.round(state.width / gridX) * gridX)
    : Math.max(minWidth, Math.round((state.width + deltaX * state.corner.x) / gridX) * gridX);
  const height = state.corner.y === 0
    ? Math.max(minHeight, Math.round(state.height / gridY) * gridY)
    : Math.max(minHeight, Math.round((state.height + deltaY * state.corner.y) / gridY) * gridY);
  if (width === state.node.dimensions.width && height === state.node.dimensions.height) return;
  state.changed = true;
  const position = {
    x: state.position.x + (state.corner.x < 0 ? state.width - width : 0),
    y: state.position.y + (state.corner.y < 0 ? state.height - height : 0),
  };
  updateNode(nodeId, {
    position,
    style: { ...(typeof state.node.style === "object" ? state.node.style : {}), width: `${width}px`, height: `${height}px` },
  });
  state.node.dimensions = { width, height };
  updateNodeInternals([nodeId]);
}

function finishResize(event?: PointerEvent) {
  const state = resize.value;
  if (!state || (event && event.pointerId !== state.pointerId)) return;
  resize.value = undefined;
  state.node.resizing = false;
  if (state.element.hasPointerCapture(state.pointerId)) state.element.releasePointerCapture(state.pointerId);
  if (!props.documentNode && findNode(nodeId) === state.node) updateNodeInternals([nodeId]);
  state.resolve();
  if (state.changed && findNode(nodeId) === state.node) emit("resized");
}

watch([() => props.readOnly, () => props.documentNode], ([readOnly, target]) => {
  if (!readOnly && !target) return;
  editingLabel.value = false;
  finishResize();
});

const editingLabel = ref(false);
const labelDraft = ref("");
const labelInput = ref<HTMLInputElement>();

async function editLabel() {
  if (props.readOnly) return;
  labelDraft.value = props.label;
  editingLabel.value = true;
  await nextTick();
  labelInput.value?.select();
}

function saveLabel() {
  if (props.readOnly || !editingLabel.value) return;
  const label = labelDraft.value.trim();
  if (label && label !== props.label) emit("rename", label);
  editingLabel.value = false;
}

function confirmLabel(event: KeyboardEvent) {
  if (props.readOnly || event.isComposing) return;
  event.preventDefault();
  saveLabel();
}

onScopeDispose(() => finishResize());
defineExpose({ element: skeletonElement, editLabel });
</script>

<style scoped lang="scss">
.nodeSkeleton {
  position: relative;
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  width: calc(224px * var(--nodeCardScale, 1));
  min-width: 160px;
  color: var(--uiTextPrimary);
  text-align: left;

  &:not(.documentNode) {
    border-radius: var(--uiRadiusMd);
    background-color: var(--uiBgNode);
    box-shadow: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &.selected {
      background-color: var(--uiNodeSelected);
    }

    .cardContainer .contentCard {
      box-shadow: none;
    }
  }

  &.documentNode {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: 100% !important;
    height: auto !important;
    min-width: 0;

    .floatingSlot {
      position: static;
      width: 100% !important;
      transform: none;

      &.topSlot { order: 0; }
      &.bottomSlot { order: 2; }
    }

    .cardContainer {
      order: 1;
      min-width: 0;

      .contentCard {
        border-radius: var(--uiRadiusMd);
        background-color: var(--uiBgNode);
        box-shadow: none;
      }
    }
  }

  &:hover,
  &.selected,
  &.resizing {
    .cardContainer .resizeHandle.resizeCorner {
      opacity: 1;
    }
  }

  &:hover .titleBar .nodeActions,
  &:focus-within .titleBar .nodeActions,
  &.selected .titleBar .nodeActions {
    visibility: visible;
  }

  .floatingSlot {
    position: absolute;
    left: 50%;
    z-index: 2;
    transform: translate3d(-50%, 0, 0);
    backface-visibility: hidden;

    &:deep(.el-card) {
      position: relative;
      z-index: 0;
      box-sizing: border-box;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiMaterialGlass);
      -webkit-backdrop-filter: blur(16px) saturate(140%);
      backdrop-filter: blur(16px) saturate(140%);
      box-shadow: var(--uiShadowFloat);
      transform: translateZ(0);
      backface-visibility: hidden;
    }

    &.topSlot {
      bottom: calc(100% + 10px);
    }
    &.bottomSlot {
      top: calc(100% + 10px);
    }

  }

  .titleBar {
    display: flex;
    flex-shrink: 0;
    box-sizing: border-box;
    height: 36px;
    min-height: 36px;
    align-items: center;
    gap: var(--uiSpace8);
    padding: 0 8px 0 10px;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .serialBadge {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      height: 20px;
      min-width: 20px;
      padding: 0 6px;
      box-sizing: border-box;
      border-radius: var(--uiRadiusFull);
      background-color: var(--uiNodeTint);
      color: var(--uiNodeText);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      line-height: 20px;
      font-weight: 600;
      font-variant-numeric: tabular-nums;
      user-select: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
    }

    .titleIcon {
      flex-shrink: 0;
      width: 16px;
      height: 16px;
      color: var(--uiTextSecondary);
    }

    .labelText {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
      color: var(--uiTextPrimary);
      user-select: none;

      &:focus-visible {
        outline: none;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFocusPlate);
      }
    }

    .labelInput {
      flex: 1;
      min-width: 0;
      width: 100%;
      height: 24px;
      padding: 0 6px;
      border: 0;
      border-radius: var(--uiRadiusSm);
      outline: none;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      caret-color: var(--uiBrand);
      font: inherit;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: 18px;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:focus {
        background: var(--uiBgElevated);
        box-shadow: none;
        caret-color: var(--uiBrand);
      }
    }

    .nodeActions {
      visibility: hidden;
      display: flex;
      flex-shrink: 0;
      gap: var(--uiSpace2);

      :deep(button) {
        min-width: 0;
        min-height: 0;
        width: 24px;
        height: 24px;
        margin: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
      }
      :deep(.touchNodeMenu) { display: none; }
    }
  }

  @media (pointer: coarse) {
    .titleBar {
      min-height: 44px;
      .nodeActions {
        visibility: visible;
        :deep(button) { display: none; }
        :deep(.touchNodeMenu) { display: inline-flex; width: 40px; height: 40px; border-radius: var(--uiRadiusFull); }
      }
    }
  }

  &.selected .titleBar .serialBadge {
    background-color: var(--uiNodeMid);
    color: var(--uiOnNodeSolid);
  }

  .cardContainer {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;

    .contentCard {
      flex: 1;
      display: flex;
      flex-direction: column;
      min-height: 0;
      box-sizing: border-box;
      border: 0;
      overflow: hidden;
      border-radius: 0 0 var(--uiRadiusMd) var(--uiRadiusMd);
      background: transparent;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);

      > .contentBody {
        padding: 4px 12px 12px;
        flex: 1;
        display: flex;
        flex-direction: column;
        min-height: 0;
        box-sizing: border-box;
      }

      .runningTrack {
        position: relative;
        flex-shrink: 0;
        height: 3px;
        margin-bottom: var(--uiSpace4);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        overflow: hidden;

        .runningBar {
          position: absolute;
          inset: 0 auto 0 0;
          width: 42%;
          border-radius: var(--uiRadiusFull);
          background: var(--uiNodeMid);
          animation: nodeProgressSlide var(--uiDurationShimmer) var(--uiEaseInOut) infinite;

          @media (prefers-reduced-motion: reduce) {
            width: 100%;
            opacity: 0.72;
            animation: none;
          }
        }
      }

      .nodeBodySlot {
        flex: 1;
        display: flex;
        flex-direction: column;
        min-height: 0;
      }
    }

    .contentCard .loadingContent {
      flex: 1;
      display: flex;
      min-height: 84px;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace8);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);

      :deep(.loadingIcon) {
        color: var(--uiBrand);
        animation: nodeLoading 1s linear infinite;
        @media (prefers-reduced-motion: reduce) {
          animation: none;
        }
      }
    }

    .resizeHandle {
      position: absolute;
      padding: 0;
      min-width: 0;
      min-height: 0;
      border: 0;
      background: transparent;
      touch-action: none;

      &.resizeEdge {
        z-index: 2;
        &.top { top: -4px; left: 6px; right: 6px; height: 8px; cursor: ns-resize; }
        &.right { top: 6px; right: -4px; bottom: 6px; width: 8px; cursor: ew-resize; }
        &.bottom { right: 6px; bottom: -4px; left: 6px; height: 8px; cursor: ns-resize; }
        &.left { top: 6px; bottom: 6px; left: -4px; width: 8px; cursor: ew-resize; }
      }

      &.resizeCorner {
        z-index: 3;
        width: 8px;
        height: 8px;
        border: 1.5px solid var(--uiNodeMid);
        border-radius: 2px;
        background: var(--uiBgNode);
        opacity: 0;

        &:focus-visible { outline: none; opacity: 1; }
        &.topLeft { top: -4px; left: -4px; cursor: nwse-resize; }
        &.topRight { top: -4px; right: -4px; cursor: nesw-resize; }
        &.bottomLeft { bottom: -4px; left: -4px; cursor: nesw-resize; }
        &.bottomRight { bottom: -4px; right: -4px; cursor: nwse-resize; }
      }
    }
  }
}

@keyframes nodeLoading {
  to {
    transform: rotate(360deg);
  }
}

@keyframes nodeProgressSlide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(240%);
  }
}
</style>
