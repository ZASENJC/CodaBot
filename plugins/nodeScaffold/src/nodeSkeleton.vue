<template>
  <div v-if="documentTarget" class="nodeDocumentPlaceholder" :style="canvasSize" aria-hidden="true" />
  <teleport :to="documentTarget ?? 'body'" :disabled="!documentTarget">
  <nodeCard
    ref="card"
    v-bind="$attrs"
    :label="label"
    :icon="icon"
    :displaySerial="displaySerial"
    :colorIndex="manualColorIndex"
    :cardScale="cardScale"
    :cardHeight="cardHeight"
    :documentNode="!!documentTarget"
    :running="isRunning"
    :readOnly="readOnly"
    :previewReady="previewReady"
    :loading="loading"
    :topWidth="topWidth"
    :bottomWidth="bottomWidth"
    @rename="node.data.label = $event"
    @error="ElMessage.error($event)"
    @wheel.capture="zoomCanvas"
    @gesturestart.capture="zoomCanvas"
    @gesturechange.capture="zoomCanvas"
    @gestureend.capture="zoomCanvas"
    @dblclick.stop="openViewer"
    @click="$event.ctrlKey && focusNode($event)"
    @contextmenu="documentTarget && openMenu($event)">
    <template #menu>
      <el-dropdown
        v-if="!readOnly"
        ref="menu"
        trigger="contextmenu"
        virtualTriggering
        :virtualRef="menuAnchor"
        placement="bottom-start"
        popperClass="nodeContextMenuPopper"
        :showArrow="false"
        :showTimeout="0"
        :hideTimeout="0"
        @command="handleCommand"
        @visibleChange="onMenuVisibleChange">
        <template #dropdown>
          <el-dropdown-menu class="nodeContextMenu">
            <el-dropdown-item command="rename" :icon="IconPencil">重命名节点</el-dropdown-item>
            <el-dropdown-item command="refresh" :icon="IconRefresh" :disabled="loading || reloading || !reloadRemoteNode">刷新节点</el-dropdown-item>
            <el-dropdown-item v-if="!documentTarget && fullscreenVisible && downloadUrl" command="preview" :icon="IconMaximize">全屏预览</el-dropdown-item>
            <el-dropdown-item command="copy" :icon="IconCopy">复制节点</el-dropdown-item>
            <el-dropdown-item command="duplicate" :icon="IconCopyPlus">创建副本</el-dropdown-item>
            <el-dropdown-item command="clipboard" :icon="IconCopy" :disabled="!copyNodeToClipboard || copyingToClipboard">
              复制到剪贴板
            </el-dropdown-item>
            <el-dropdown-item
              v-if="!documentTarget"
              command="colorMenu"
              :icon="IconPalette"
              @mouseenter="colorMenuVisible = true">
              <el-popover
                v-model:visible="colorMenuVisible"
                trigger="hover"
                placement="right-start"
                :width="184"
                :offset="8"
                :showArrow="false"
                :showAfter="0"
                :hideAfter="120">
                <template #reference>
                  <span class="colorMenuTrigger">
                    <span>节点颜色</span>
                    <span class="currentColorDot" :style="{ background: `var(--uiNode${effectiveColorIndex}Mid)` }" aria-hidden="true" />
                    <icon-chevron-right class="submenuArrow" :size="14" aria-hidden="true" />
                  </span>
                </template>
                <nodeColors :manualColorIndex="manualColorIndex" :effectiveColorIndex="effectiveColorIndex" @select="selectNodeColor" />
              </el-popover>
            </el-dropdown-item>
            <el-dropdown-item divided command="delete" class="deleteNodeItem" :icon="IconTrash">删除节点</el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>
    </template>
    <template v-if="documentTarget || (topVisible && slotsVisible)" #top>
      <slot name="top">
        <mediaToolbar :url="downloadUrl" :name="downloadName" :fullscreenVisible="fullscreenVisible"
          @fullscreen="emit('fullscreen')">
          <slot name="topActions" />
          <slot name="topRightActions" />
        </mediaToolbar>
      </slot>
    </template>
    <template v-if="$slots.bottom && (documentTarget || (bottomVisible && slotsVisible))" #bottom>
      <slot name="bottom" />
    </template>
    <template #actions>
      <el-button class="touchNodeMenu" :icon="IconDots" text aria-label="节点操作" @click.stop="openMenu" />
      <el-button
        :icon="IconRefresh"
        :loading="loading || reloading"
        :disabled="loading || !reloadRemoteNode"
        text
        title="刷新节点"
        aria-label="刷新节点"
        @click.stop="reloadNode" />
      <el-button :icon="IconTrash" text title="移除节点" aria-label="移除节点" @click.stop="deleteNode" :loading="deleting" />
    </template>
    <template #loading>
      <nodeSpinner class="loadingIcon" :size="24" />
      <span>加载中...</span>
    </template>
    <template #ports>
      <template v-for="group in handleGroups" :key="group.type">
        <nodePort
          v-for="(item, index) in group.items"
          :id="item.id"
          :key="item.id"
          v-show="!documentTarget"
          :class="{
            connected: isHandleConnected(item),
            connectedNodeActive: isHandleNodeActive(item),
            linking: localStartHandle?.id === item.id && localStartHandle.type === group.type,
          }"
          :type="group.type"
          :connectable="!readOnly && !loading"
          :position="group.position"
          :isValidConnection="validateConnection"
          :data-connection-status="getHandleStatus(item)"
          :style="{ top: `${((index + 1) / (group.items.length + 1)) * 100}%` }"
          :title="`${item.label ?? item.id} · ${Array.isArray(item.dataType) ? item.dataType.join(' / ') : item.dataType}`"
          :aria-label="`${item.label ?? item.id} · ${Array.isArray(item.dataType) ? item.dataType.join(' / ') : item.dataType}`" />
      </template>
    </template>
    <slot />
  </nodeCard>
  </teleport>
</template>

<script setup lang="ts">
import { nodeColorCount, nodeColorIndex } from "@coda/tokens";
import nodeSpinner from "./nodeSpinner.vue";
import { computed, inject, nextTick, onScopeDispose, ref, shallowRef, watch, watchEffect, type Component, type ShallowRef } from "vue";
import nodeCard from "@coda/canvas/nodeCard";
import nodePort from "@coda/canvas/nodePort";
import mediaToolbar from "@coda/canvas/mediaToolbar";
import nodeColors from "@coda/canvas/nodeColors";
import { Position, getTransformForBounds, pointToRendererPoint, useNode, useVueFlow, wheelDelta } from "@vue-flow/core";
import {
  IconRefresh,
  IconTrash,
  IconCopy,
  IconCopyPlus,
  IconMaximize,
  IconPalette,
  IconChevronRight,
  IconDots,
  IconPencil,
} from "@tabler/icons-vue";
import { ElButton, ElDropdown, ElDropdownMenu, ElDropdownItem, ElPopover, ElMessage } from "element-plus";
import type { DropdownInstance } from "element-plus";
import { getCardScale, validateConnection } from "./connection";
import { useNodeEvent } from "./nodeEvent";
import type { NodeConnectionFeedback, NodeData, NodeHandle } from "./connection";
import type { NodeDocumentContext } from "./nodeDocument";

defineOptions({ inheritAttrs: false });

const topVisible = defineModel<boolean>("topVisible", { default: false });
const bottomVisible = defineModel<boolean>("bottomVisible", { default: false });
const emit = defineEmits<{ fullscreen: [] }>();
const props = withDefaults(
  defineProps<
    NodeData & {
      icon?: Component;
      loading?: boolean;
      running?: boolean;
      readOnly?: boolean;
      previewReady?: boolean;
      topWidth?: string | number;
      bottomWidth?: string | number;
      downloadUrl?: string;
      downloadName?: string;
      fullscreenVisible?: boolean;
    }
  >(),
  {
    label: "未命名节点",
    handles: () => [],
    outputs: () => ({}),
    running: false,
    previewReady: true,
    readOnly: false,
    fullscreenVisible: true,
    topWidth: "20vw",
    bottomWidth: "20vw",
  }
);
const isRunning = computed(() => Boolean(props.loading || props.running));
const handleGroups = computed(() => [
  { type: "target" as const, position: Position.Left, items: props.handles.filter((item) => item.type === "target") },
  { type: "source" as const, position: Position.Right, items: props.handles.filter((item) => item.type === "source") },
]);
const cardScale = computed(() => getCardScale(node));
const cardHeight = computed(() => Math.ceil(Math.max(112 * cardScale.value, ...handleGroups.value.map((group) => (group.items.length + 1) * 44)) / 16) * 16);
const { id: nodeId, node } = useNode();
const documentContext = inject<NodeDocumentContext | undefined>("nodeDocument", undefined);
const documentTarget = computed(() => props.readOnly ? undefined : documentContext?.targets.get(nodeId));
const card = ref<InstanceType<typeof nodeCard>>();
const canvasSize = shallowRef<{ width: string; height: string }>();
const colorMenuVisible = ref(false);

const displaySerial = computed(() => {
  const raw = Number((node as typeof node & { serial?: number }).serial);
  return Number.isInteger(raw) && raw > 0 ? raw : 1;
});
const manualColorIndex = computed(() => {
  const raw = Number((node as typeof node & { colorIndex?: number }).colorIndex);
  return Number.isInteger(raw) && raw >= 0 && raw < nodeColorCount ? raw : undefined;
});
const effectiveColorIndex = computed(() => nodeColorIndex(displaySerial.value, manualColorIndex.value));

let documentLease: symbol | undefined;
function mountDocument(target: HTMLElement) {
  if (props.readOnly) throw new Error("只读节点不能挂载到工作区文档");
  const element = card.value?.element;
  if (!documentContext || !element || !target.isConnected) throw new Error("节点视图尚未就绪");
  if (!documentTarget.value) canvasSize.value = {
    width: `${element.offsetWidth || node.dimensions.width || 224}px`,
    height: `${element.offsetHeight || node.dimensions.height || 144}px`,
  };
  const lease = Symbol();
  documentLease = lease;
  // ACT: 只移动原节点的界面，保留工作台中的运行实例和尺寸；同一节点仅允许一个文档显示位置。
  documentContext.targets.set(nodeId, target);
  return () => {
    if (documentLease !== lease) return;
    documentLease = undefined;
    documentContext.targets.delete(nodeId);
    void nextTick(() => {
      if (!documentTarget.value) updateNodeInternals([nodeId]);
    });
  };
}
watch(() => props.loading, loading => {
  if (props.readOnly) return;
  if (loading) {
    if (documentContext?.mounts.get(nodeId) === mountDocument) documentContext.mounts.delete(nodeId);
  } else documentContext?.mounts.set(nodeId, mountDocument);
}, { immediate: true });
onScopeDispose(() => {
  documentLease = undefined;
  if (documentContext?.mounts.get(nodeId) !== mountDocument) return;
  documentContext.mounts.delete(nodeId);
  documentContext.targets.delete(nodeId);
});
const selectionConnection = inject<ShallowRef<NodeConnectionFeedback | undefined> | undefined>("selectionConnection", undefined);
const nodeEvent = useNodeEvent();
if (!props.readOnly) node.isValidTargetPos = (...args) => !props.readOnly && nodeEvent.emit("canConnect", ...args);
const {
  d3Zoom,
  d3Selection,
  zoomActivationKeyCode,
  zoomOnPinch,
  setViewport,
  minZoom,
  maxZoom,
  viewport,
  vueFlowRef,
  addNodes,
  addEdges,
  toObject,
  getNodes,
  getSelectedNodes,
  findNode,
  addSelectedNodes,
  removeSelectedElements,
  removeNodes,
  removeEdges,
  updateNodeInternals,
  connectionLookup,
  connectionStartHandle,
  connectionEndHandle,
  connectionStatus,
  onPaneClick,
  onPaneContextMenu,
  onSelectionContextMenu,
  onConnectStart,
  onMoveStart,
  onNodeContextMenu,
  onNodeDragStart,
  onNodeDragStop,
  onNodeClick,
  onSelectionStart,
  onSelectionEnd,
  userSelectionActive,
} = useVueFlow();
const localStartHandle = computed(() => (connectionStartHandle.value?.nodeId === nodeId ? connectionStartHandle.value : undefined));
const localEndHandle = computed(() => (connectionEndHandle.value?.nodeId === nodeId ? connectionEndHandle.value : undefined));
const localSelectionConnection = computed(() => (selectionConnection?.value?.nodeId === nodeId ? selectionConnection.value : undefined));
const connectedHandles = computed<Set<string>>((previous) => {
  const connected = new Set(
    props.handles.filter((item) => connectionLookup.value.get(`${nodeId}-${item.type}-${item.id}`)?.size).map((item) => `${item.type}-${item.id}`)
  );
  return previous?.size === connected.size && [...connected].every((key) => previous.has(key)) ? previous : connected;
});

function onMenuVisibleChange(visible: boolean) {
  if (!visible) colorMenuVisible.value = false;
}

function selectNodeColor(index?: number) {
  if (props.readOnly) return;
  if (index === undefined) Reflect.deleteProperty(node, "colorIndex");
  else Reflect.set(node, "colorIndex", index);
  colorMenuVisible.value = false;
  menu.value?.handleClose();
}

function openViewer() {
  // 与顶部"全屏"按钮同条件，复用各节点自身的查看器（图片预览、视频全屏、文本全屏）。
  if (!props.readOnly && !documentTarget.value && props.fullscreenVisible && props.downloadUrl) emit("fullscreen");
}

async function focusNode(event: MouseEvent) {
  if (documentTarget.value) return;
  const element = event.currentTarget as HTMLElement;
  await nextTick();
  const flowElement = vueFlowRef.value;
  if (!flowElement || !element.isConnected) return;
  const flowRect = flowElement.getBoundingClientRect();
  const agentWidth = Math.max(0, parseFloat(getComputedStyle(flowElement).getPropertyValue("--agentWidth")) || 0);
  const availableWidth = flowRect.width - agentWidth;
  if (availableWidth <= 0 || flowRect.height <= 0) return;
  const rects = [element, ...element.querySelectorAll<HTMLElement>(":scope > .floatingSlot")]
    .filter((item) => item.getClientRects().length)
    .map((item) => item.getBoundingClientRect());
  const left = Math.min(...rects.map((rect) => rect.left));
  const top = Math.min(...rects.map((rect) => rect.top));
  const origin = pointToRendererPoint({ x: left - flowRect.left, y: top - flowRect.top }, viewport.value);
  const targetViewport = getTransformForBounds(
    {
      ...origin,
      width: (Math.max(...rects.map((rect) => rect.right)) - left) / viewport.value.zoom,
      height: (Math.max(...rects.map((rect) => rect.bottom)) - top) / viewport.value.zoom,
    },
    availableWidth, flowRect.height, minZoom.value, maxZoom.value, 0.2
  );
  await setViewport(targetViewport, { duration: 300 });
}

let gestureScale: number | undefined;
function zoomCanvas(event: WheelEvent | (Event & { scale: number; clientX?: number; clientY?: number })) {
  if (event.type === "gestureend") gestureScale = undefined;
  else if (event.type === "gesturestart" && "scale" in event && Number.isFinite(event.scale) && event.scale > 0) {
    gestureScale = event.scale;
  }
  if (documentTarget.value || document.fullscreenElement || !d3Zoom.value || !d3Selection.value) return;
  let factor: number;
  if ("scale" in event) {
    if (!zoomOnPinch.value || !Number.isFinite(event.scale) || event.scale <= 0) return;
    factor = event.type === "gesturechange" && gestureScale !== undefined && gestureScale > 0 ? event.scale / gestureScale : 1;
    gestureScale = event.type === "gestureend" ? undefined : event.scale;
  } else {
    if (!(zoomActivationKeyCode.value === true || (event.ctrlKey && zoomOnPinch.value))) return;
    factor = gestureScale !== undefined && event.ctrlKey ? 1 : 2 ** wheelDelta(event);
  }
  const bounds = d3Selection.value.node()?.getBoundingClientRect();
  if (!bounds) return;
  event.preventDefault();
  event.stopPropagation();
  if (!Number.isFinite(factor) || factor <= 0 || factor === 1) return;
  const x = typeof event.clientX === "number" && (event.clientX || event.clientY) ? event.clientX : bounds.left + bounds.width / 2;
  const y = typeof event.clientY === "number" && (event.clientX || event.clientY) ? event.clientY : bounds.top + bounds.height / 2;
  d3Zoom.value.scaleBy(d3Selection.value, factor, [x - bounds.left, y - bounds.top]);
}

const slotsHiddenByInteraction = ref(false);
// ACT: 多选只操作节点；未选中的节点仍可通过 v-model 主动打开槽位。
const slotsVisible = computed(() => !slotsHiddenByInteraction.value && !node.dragging && !userSelectionActive.value && (!node.selected || getSelectedNodes.value.length <= 1));
watch(() => [node.selected, getSelectedNodes.value.length], () => {
  slotsHiddenByInteraction.value = false;
}, { flush: "sync" });
onSelectionStart(() => {
  slotsHiddenByInteraction.value = true;
});
onSelectionEnd(() => {
  slotsHiddenByInteraction.value = false;
});
onNodeDragStart(({ nodes }) => {
  if (nodes.some((item) => item.id === nodeId)) slotsHiddenByInteraction.value = true;
});
onNodeDragStop(() => {
  slotsHiddenByInteraction.value = false;
});
onNodeClick(({ node: clickedNode }) => {
  if (clickedNode.id === nodeId) slotsHiddenByInteraction.value = false;
});
const reloadRemoteNode = inject<((type: string) => Promise<void>) | undefined>("reloadRemoteNode", undefined);
const reloading = ref(false);
const deleting = ref(false);
const menu = ref<DropdownInstance>();
const menuAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
onPaneClick(() => menu.value?.handleClose());
onPaneContextMenu(() => menu.value?.handleClose());
onSelectionContextMenu(() => menu.value?.handleClose());
onConnectStart(() => menu.value?.handleClose());
onMoveStart(() => menu.value?.handleClose());
onNodeContextMenu(({ event, node }) => {
  if (node.id === nodeId) void openMenu(event);
  else menu.value?.handleClose();
});

async function reloadNode() {
  if (props.readOnly || !reloadRemoteNode || reloading.value) return;
  reloading.value = true;
  try {
    await reloadRemoteNode(node.type);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "节点刷新失败");
  } finally {
    reloading.value = false;
  }
}

async function openMenu(event: MouseEvent | TouchEvent) {
  if (props.readOnly) return;
  event.preventDefault();
  if (documentTarget.value) event.stopPropagation();
  menu.value?.handleClose();
  const point = "changedTouches" in event ? event.changedTouches[0] : event;
  if (!point) return;
  menuAnchor.value = { getBoundingClientRect: () => new DOMRect(point.clientX, point.clientY, 0, 0) };
  await nextTick();
  menu.value?.handleOpen();
}

async function deleteNode() {
  if (props.readOnly || deleting.value) return;
  deleting.value = true;
  try {
    await nodeEvent.emit("delete");
    removeNodes(nodeId);
  } catch (error) {
    const message = (error as { response?: { data?: { message?: string } } })?.response?.data?.message;
    ElMessage.error(message || (error instanceof Error ? error.message : "节点删除失败"));
  } finally {
    deleting.value = false;
  }
}

const copyNodeToClipboard = inject<((node: { type?: string; data: NodeData }) => Promise<void>) | undefined>("copyNodeToClipboard", undefined);
const copyingToClipboard = ref(false);

async function handleCommand(command: string) {
  if (props.readOnly) return;
  if (command === "rename") { void card.value?.editLabel(); return; }
  if (command === "refresh") { await reloadNode(); return; }
  if (command === "preview") { openViewer(); return; }
  if (command === "colorMenu") {
    colorMenuVisible.value = !colorMenuVisible.value;
    return;
  }
  if (command === "clipboard" && copyNodeToClipboard && !copyingToClipboard.value) {
    copyingToClipboard.value = true;
    try {
      const patch = await nodeEvent.emit("copy");
      const data = { ...node.data, ...patch };
      await copyNodeToClipboard({ type: node.type, data });
      ElMessage.success("已复制到剪贴板");
    } catch (error) {
      ElMessage.error(error instanceof Error ? error.message : "节点复制失败");
    } finally {
      copyingToClipboard.value = false;
    }
  }
  if (command === "delete") void deleteNode();
  if (command === "copy" || command === "duplicate") {
    let data: NodeData;
    try {
      const patch = await nodeEvent.emit("copy");
      data = JSON.parse(JSON.stringify({ ...node.data, ...patch }));
    } catch (error) {
      ElMessage.error(error instanceof Error ? error.message : "节点复制失败");
      return;
    }
    if (findNode(nodeId) !== node) return;
    const id = crypto.randomUUID();
    const incomingEdges = command === "duplicate" ? toObject().edges.filter((edge) => edge.target === nodeId) : [];
    const copyPosition = { x: node.position.x, y: node.position.y + node.dimensions.height + 32 };
    const nearbyNodes = getNodes.value
      .filter(
        (item) =>
          item.parentNode === node.parentNode &&
          item.position.x < copyPosition.x + node.dimensions.width &&
          item.position.x + item.dimensions.width > copyPosition.x
      )
      .sort((a, b) => a.position.y - b.position.y);
    for (const item of nearbyNodes) {
      if (copyPosition.y < item.position.y + item.dimensions.height + 32 && copyPosition.y + node.dimensions.height + 32 > item.position.y)
        copyPosition.y = item.position.y + item.dimensions.height + 32;
    }
    removeSelectedElements();
    addNodes({
      id,
      zIndex: node.zIndex,
      type: node.type,
      position: copyPosition,
      style: typeof node.style === "object" && node.style ? { ...node.style } : undefined,
      data: { ...data, label: `${props.label} - 副本` },
      parentNode: node.parentNode,
    });
    await nextTick();
    addSelectedNodes([findNode(id)!]);
    addEdges(incomingEdges.map((edge) => ({ ...JSON.parse(JSON.stringify(edge)), id: crypto.randomUUID(), target: id, selected: false })));
  }
}

function isHandleConnected(item: NodeHandle) {
  return connectedHandles.value.has(`${item.type}-${item.id}`);
}

function isHandleNodeActive(item: NodeHandle) {
  const connections = connectionLookup.value.get(`${nodeId}-${item.type}-${item.id}`);
  if (!connections?.size) return false;
  if (node.selected || node.dragging) return true;
  for (const connection of connections.values()) {
    const otherNode = findNode(item.type === "source" ? connection.target : connection.source);
    if (otherNode?.selected || otherNode?.dragging) return true;
  }
  return false;
}

function getHandleStatus(item: NodeHandle) {
  const selection = localSelectionConnection.value;
  if (selection?.handles.some((handle) => handle.id === item.id && handle.type === item.type)) return selection.status;
  const target = localEndHandle.value;
  return target?.id === item.id && target.type === item.type ? connectionStatus.value : null;
}

watchEffect(() => {
  if (props.readOnly || props.loading) return;
  // 仅同步端口快照供跨节点校验；端口状态由具体 node 维护。
  if (JSON.stringify(node.data.handles) !== JSON.stringify(props.handles)) node.data.handles = props.handles.map((item) => ({ ...item }));
});
watchEffect(() => {
  if (props.readOnly || props.loading) return;
  // 输出由 node 持有，工作台仅共享当前值；不使用 JSON 比较或触发端口重测。
  node.data.outputs = props.outputs;
});
// 比较内容，避免内联数组的新引用触发渲染循环。
watch(
  () => JSON.stringify([props.label, props.handles, props.readOnly]),
  () => {
    if (props.readOnly || props.loading) return;
    removeEdges((edges) =>
      edges.filter(
        (edge) =>
          (edge.source === nodeId && !props.handles.some((item) => item.type === "source" && item.id === edge.sourceHandle)) ||
          (edge.target === nodeId && !props.handles.some((item) => item.type === "target" && item.id === edge.targetHandle))
      )
    );
    if (!documentTarget.value) updateNodeInternals([nodeId]);
  },
  { flush: "post" }
);
</script>

<style scoped lang="scss">
.colorMenuTrigger {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;

  .currentColorDot {
    width: 10px;
    height: 10px;
    border-radius: var(--uiRadiusFull);
    margin-left: auto;
    flex-shrink: 0;
  }

  .submenuArrow {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }
}

:global(.nodeContextMenu .deleteNodeItem:not(.is-disabled)) {
  color: var(--uiDangerText);
}
:global(.nodeContextMenu .deleteNodeItem:not(.is-disabled):hover),
:global(.nodeContextMenu .deleteNodeItem:not(.is-disabled):focus) {
  background-color: var(--uiDangerTint) !important;
  color: var(--uiDangerText) !important;
}

</style>
