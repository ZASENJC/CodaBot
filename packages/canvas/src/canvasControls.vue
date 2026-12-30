<template>
  <mini-map
    v-if="showMap"
    class="canvasMiniMap"
    position="bottom-right"
    :width="160"
    :height="112"
    :pannable="true"
    :zoomable="true"
    :nodeBorderRadius="2"
    :nodeColor="getMiniMapNodeColor"
    nodeStrokeColor="transparent"
    :nodeStrokeWidth="0"
    maskColor="color-mix(in oklch, var(--uiBgCanvas) 60%, transparent)" />
  <panel class="canvasControlsPanel" :class="{ collapsedMode: collapsible }" position="bottom-left">
    <transition name="controlsFold" @after-leave="onCapsulesHidden">
      <div v-show="!collapsible || toolsExpanded" class="canvasControlsCapsules" :class="{ floatingCapsules: floatingUp, foldingInPlace: collapsible && !floatingUp }">
        <div class="canvasControlsCard">
          <div class="canvasControls">
            <button type="button" class="toolButton" :disabled="!canArrange" title="整理工作台" aria-label="整理工作台" @click="arrangeNodes">
              <icon-sitemap :size="18" />
            </button>
            <button type="button" class="toolButton" :class="{ activeTool: showMap }" :aria-pressed="showMap"
              aria-label="显示或隐藏地图" :title="showMap ? '隐藏地图' : '显示地图'" @click="showMap = !showMap">
              <icon-map :size="18" />
            </button>
            <button type="button" class="toolButton" :class="{ activeTool: snapEnabled }" :aria-pressed="snapEnabled"
              aria-label="网格吸附" :title="snapEnabled ? '关闭网格吸附' : '开启网格吸附'" @click="snapEnabled = !snapEnabled">
              <icon-magnet :size="18" />
            </button>
            <button type="button" class="toolButton" :class="{ activeTool: showEdges }" :aria-pressed="showEdges"
              aria-label="显示或隐藏连线" :title="showEdges ? '隐藏连线' : '显示连线'" @click="showEdges = !showEdges">
              <icon-arrow-guide :size="18" />
            </button>
            <button type="button" class="toolButton" title="适应视图" aria-label="适应视图" @click="controller.run('fitView')">
              <icon-focus-centered :size="18" />
            </button>
          </div>
          <div v-if="undoPopoverVisible" class="zoomMenu">
            <button type="button" @click="undoArrange">撤销整理</button>
          </div>
        </div>
        <div class="canvasControlsCard zoomCapsule">
          <div class="canvasControls">
            <button type="button" class="toolButton" title="缩小" aria-label="缩小" @click="controller.run('zoomOut')">
              <icon-minus :size="16" />
            </button>
            <button type="button" class="toolButton zoomPercentButton" :class="{ activeTool: zoomMenuVisible }"
              aria-label="缩放菜单" title="缩放菜单（滚轮调整缩放）" :aria-expanded="zoomMenuVisible"
              @click="zoomMenuVisible = !zoomMenuVisible; undoPopoverVisible = false"
              @wheel.stop.prevent="$event.deltaY && setZoom(Math.min(800, Math.max(20, zoomPercent - Math.sign($event.deltaY))))">
              {{ zoomPercent }}%
            </button>
            <button type="button" class="toolButton" title="放大" aria-label="放大" @click="controller.run('zoomIn')">
              <icon-plus :size="16" />
            </button>
          </div>
          <div v-if="zoomMenuVisible" class="zoomMenu" @keydown.stop.esc="closeMenus">
            <label><input type="number" :value="zoomPercent" min="20" max="800" aria-label="缩放百分比" @change="changeZoom">%</label>
            <button type="button" @click="controller.run('zoomIn')">放大</button>
            <button type="button" @click="controller.run('zoomOut')">缩小</button>
            <button type="button" @click="setZoom(100)">重置缩放</button>
            <button type="button" @click="controller.run('fitView')">适合屏幕</button>
          </div>
        </div>
      </div>
    </transition>
    <button v-if="collapsible" type="button" class="toolsToggle floatButton" :class="{ activeToggle: toolsExpanded }"
      :aria-expanded="toolsExpanded" :aria-label="toolsExpanded ? '收起工作台工具' : '展开工作台工具'"
      @click="toggleTools">
      <icon-x v-if="toolsExpanded" :size="18" aria-hidden="true" />
      <icon-adjustments-horizontal v-else :size="18" aria-hidden="true" />
    </button>
  </panel>
</template>

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, ref, watch } from "vue";
import { Panel, type GraphNode, type XYPosition } from "@vue-flow/core";
import { IconAdjustmentsHorizontal, IconArrowGuide, IconFocusCentered, IconMagnet, IconMap, IconMinus, IconPlus, IconSitemap, IconX } from "@tabler/icons-vue";
import "@vue-flow/minimap/dist/style.css";
import type { CanvasController } from "./host";
import { useLayout } from "./layout";
import { nodeColorIndex } from "@coda/tokens";
import type { arrangeCanvas } from "./arrangeCanvas";

const MiniMap = defineAsyncComponent(() => import("@vue-flow/minimap").then(module => module.MiniMap));
const props = defineProps<{
  controller: CanvasController;
  binding: string;
  fallbackWidth?: number;
  arrange: typeof arrangeCanvas;
  batchHistory: (action: () => Promise<void>) => Promise<void>;
}>();
const emit = defineEmits<{ error: [message: string] }>();
const snapEnabled = defineModel<boolean>("snapEnabled", { required: true });
const showEdges = defineModel<boolean>("showEdges", { required: true });
const showMap = ref(false);
const zoomMenuVisible = ref(false);
const { flow, zoomPercent, setZoom } = props.controller;
const { dimensions, updateNode } = flow;
// 画布实际宽度（含窗口缩窄或右侧停靠 Agent 挤压）≤940px 时，不往上挤，直接在原位折叠成一颗圆钮（兼容独立应用 68px 左边距不与居中底部胶囊碰撞）。
// 画布尚未测出尺寸时按可用区域（分屏时是所在分区）估计。
const collapsible = computed(() => (dimensions.value.width || (props.fallbackWidth ?? window.innerWidth)) <= 940);
const toolsExpanded = ref(false);
const floatingUp = ref(false);
function onCapsulesHidden() {
  if (!toolsExpanded.value) floatingUp.value = false;
}
function closeMenus() {
  zoomMenuVisible.value = false;
  undoPopoverVisible.value = false;
}
function toggleTools() {
  closeMenus();
  toolsExpanded.value = !toolsExpanded.value;
  if (toolsExpanded.value) floatingUp.value = true;
}
function changeZoom(event: Event) {
  const input = event.target as HTMLInputElement;
  if (input.validity.valid && input.value) setZoom(input.valueAsNumber);
  else input.value = String(zoomPercent.value);
}
watch(collapsible, () => {
  closeMenus();
  toolsExpanded.value = false;
  floatingUp.value = false;
});
function onOutsidePointerDown(event: PointerEvent) {
  if (event.target instanceof Element && event.target.closest(".canvasControlsPanel")) return;
  toolsExpanded.value = false;
  closeMenus();
}
function onEscapeKey(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  toolsExpanded.value = false;
  closeMenus();
}
const layoutSnapshot = ref<{ id: string; position: XYPosition }[]>();
const undoPopoverVisible = ref(false);
watch(() => toolsExpanded.value || zoomMenuVisible.value || undoPopoverVisible.value, visible => {
  if (visible) {
    window.addEventListener("pointerdown", onOutsidePointerDown, true);
    window.addEventListener("keydown", onEscapeKey);
  } else {
    window.removeEventListener("pointerdown", onOutsidePointerDown, true);
    window.removeEventListener("keydown", onEscapeKey);
  }
});
const layout = useLayout(flow, props.arrange, error => {
  emit("error", error instanceof Error ? error.message : "整理工作台失败");
});
const canArrange = computed(() => !!props.binding && layout.canArrange.value);
defineExpose({ arrangeNodes });

function getMiniMapNodeColor(node: GraphNode) {
  if (node.type === "canvasGroup") return "var(--uiFillDefault)";
  const rawNode = node as GraphNode & { serial?: unknown; colorIndex?: unknown };
  const colorIndex = typeof rawNode.colorIndex === "number" ? rawNode.colorIndex : undefined;
  const order = rawNode.serial ?? node.data?.serial;
  const serial = Number.isInteger(order) && order > 0 ? order : 1;
  const idx = nodeColorIndex(serial, colorIndex);
  return `var(--uiNode${idx}Mid)`;
}

watch(
  () => props.binding,
  () => {
    layout.cancel();
    layoutSnapshot.value = undefined;
    undoPopoverVisible.value = false;
  },
  { flush: "sync" }
);
onBeforeUnmount(() => {
  window.removeEventListener("pointerdown", onOutsidePointerDown, true);
  window.removeEventListener("keydown", onEscapeKey);
});

async function arrangeNodes() {
  if (!canArrange.value) return;
  closeMenus();
  await layout.arrange(({ snapshot }) => {
    layoutSnapshot.value = snapshot;
    undoPopoverVisible.value = true;
  }, props.batchHistory);
}

async function undoArrange() {
  const snapshot = layoutSnapshot.value;
  if (!snapshot) return;
  try {
    await props.batchHistory(async () => {
      const nodeIds = new Set(flow.nodes.value.map((node) => node.id));
      snapshot.forEach(({ id, position }) => {
        if (nodeIds.has(id)) updateNode(id, { position });
      });
      layoutSnapshot.value = undefined;
      undoPopoverVisible.value = false;
    });
  } catch (error) {
    emit("error", error instanceof Error ? error.message : "撤销整理失败");
  }
}
</script>

<style lang="scss" scoped>
// 左下角在独立应用下让开 44px 用户菜单按钮，在 Coda Bot 专用左侧切换轨模式下由宿主将 --userMenuCanvasOffset 设为 16px。
.canvasControlsPanel.vue-flow__panel {
  position: absolute;
  display: flex;
  align-items: center;
  margin: 16px 16px max(var(--uiSpace16), env(safe-area-inset-bottom)) var(--userMenuCanvasOffset, calc(max(var(--uiSpace16), env(safe-area-inset-left)) + 44px + var(--uiSpace8)));
}

.canvasMiniMap.vue-flow__minimap {
  width: 160px;
  height: 112px;
  margin: var(--canvasMapMargin, 16px);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);
  overflow: hidden;

  :deep(svg) {
    display: block;
  }

  :deep(.vue-flow__minimap-mask) {
    stroke: none;
    stroke-width: 0;
  }
}

// 折叠态圆钮固定在原位（与底部居中工具胶囊齐平），展开时上方胶囊以左下角为原点缩放弹出。
.toolsToggle {
  width: 40px;
  height: 40px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border: 0;
  border-radius: var(--uiRadiusFull);
  color: var(--uiTextPrimary);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  cursor: pointer;
  margin: 0;
  flex-shrink: 0;
  font: inherit;

  &.activeToggle {
    background: var(--uiFillStrong);
  }
}

.canvasControlsCapsules {
  display: flex;
  align-items: center;
  gap: 8px;
  transform-origin: left center;

  &.foldingInPlace {
    position: absolute;
    left: 0;
    bottom: 0;
    width: max-content;
    pointer-events: none;
  }

  &.floatingCapsules {
    position: absolute;
    left: 0;
    bottom: calc(100% + var(--uiSpace8) + var(--canvasToolsLift, 0px));
    flex-wrap: wrap;
    width: max-content;
    max-width: calc(100cqw - 44px - 40px);
    transform-origin: left bottom;
  }
}

.controlsFold-enter-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo), transform var(--uiDurationBase) var(--uiEaseOutExpo);
}
.controlsFold-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit);
}
.controlsFold-enter-from,
.controlsFold-leave-to {
  opacity: 0;
  transform: scale(0.86);
}

.canvasControlsCard {
  position: relative;
  padding: 4px;
  height: 40px;
  box-sizing: border-box;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);
}

.canvasControls {
  display: flex;
  align-items: center;
  gap: 4px;
  height: 32px;

  .toolButton {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 0;
    min-height: 0;
    border: 0;
    background: transparent;
    cursor: pointer;
    &:disabled { color: var(--uiTextDisabled); cursor: default; }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    width: 32px;
    height: 32px;
    flex-shrink: 0;
    margin: 0;
    padding: 0;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextPrimary);
    font-size: 12px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
    }

    &.activeTool {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    &.zoomPercentButton {
      width: auto;
      min-width: 48px;
      padding: 0 6px;
    }
  }
}

.zoomMenu {
  display: grid;
  position: absolute;
  bottom: calc(100% + 8px);
  left: 0;
  width: 148px;
  padding: 6px;
  gap: var(--uiSpace2);
  color: var(--uiTextPrimary);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
  border-radius: var(--uiRadiusMd);
  font-size: var(--uiFontBodySm);
  button, label {
    display: flex;
    justify-content: flex-start;
    align-items: center;
    padding: 0 10px;
    height: 32px;
    font: inherit;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: inherit;
    &:hover, &:focus-visible { background: var(--uiFillDefault); }
  }
  button { cursor: pointer; }
  input { width: 100%; min-width: 0; color: inherit; border: 0; background: transparent; }
}
.zoomCapsule .zoomMenu { left: auto; right: 0; }

@container canvasWorkspace (max-width: 640px) {
  .toolsToggle {
    width: 44px;
    height: 44px;
  }
  .canvasControlsCard { height: 48px; }
  .canvasControls {
    height: 40px;
    .toolButton { width: 40px; height: 40px; }
  }
  .canvasMiniMap.vue-flow__minimap { bottom: calc(76px + var(--canvasToolsLift, 0px) + env(safe-area-inset-bottom)); margin: 12px; }
}
</style>
