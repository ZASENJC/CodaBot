<template>
  <handle :type="type" :position="position" class="nodeHandle" @pointermove="moveHandle" @pointerleave="resetHandle" @pointercancel="resetHandle">
    <span class="handleDot" aria-hidden="true" />
  </handle>
</template>

<script setup lang="ts">
import { Handle, type Position } from "@vue-flow/core";

defineProps<{ type: "source" | "target"; position: Position }>();

function moveHandle(event: PointerEvent) {
  if (event.pointerType === "touch") return;
  const element = event.currentTarget as HTMLElement;
  const rect = element.getBoundingClientRect();
  if (!rect.width || !rect.height) return;
  // 以 Handle 中心为原点，按工作台缩放还原距离，限制总偏移半径为 4px。
  const x = ((event.clientX - rect.left - rect.width / 2) / rect.width) * 14;
  const y = ((event.clientY - rect.top - rect.height / 2) / rect.height) * 14;
  const strength = Math.min(0.25, 4 / (Math.hypot(x, y) || 1));
  element.style.setProperty("--handleX", `${x * strength}px`);
  element.style.setProperty("--handleY", `${y * strength}px`);
}

function resetHandle(event: PointerEvent) {
  const element = event.currentTarget as HTMLElement;
  element.style.removeProperty("--handleX");
  element.style.removeProperty("--handleY");
}
</script>

<style scoped lang="scss">
.nodeHandle {
  z-index: 4;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 14px;
  border: 0;
  background: transparent;

  &.vue-flow__handle-left {
    left: -7px;
  }

  &.vue-flow__handle-right {
    right: -7px;
  }

  &::before {
    content: "";
    position: absolute;
    inset: -12px;
    border-radius: var(--uiRadiusFull);
  }

  .handleDot {
    pointer-events: none;
    width: 10px;
    height: 10px;
    box-sizing: border-box;
    border-radius: var(--uiRadiusFull);
    background-color: var(--uiBgNode);
    border: 2px solid var(--uiNodeMid);
    transform: translate(var(--handleX, 0px), var(--handleY, 0px));
    transition: transform var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard), border-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &.connected .handleDot {
    background-color: var(--uiNodeMid);
    border-color: var(--uiNodeMid);
  }

  &:hover .handleDot,
  &.linking .handleDot,
  &.connecting .handleDot,
  &[data-connection-status="valid"] .handleDot {
    transform: translate(var(--handleX, 0px), var(--handleY, 0px)) scale(1.25);
  }

  &[data-connection-status="invalid"] {
    cursor: not-allowed;

    .handleDot {
      background-color: var(--uiDangerTint);
      border-color: var(--uiDangerIcon);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .handleDot {
      transform: none;
      transition: none;
    }
  }
}
</style>
