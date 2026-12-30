<template>
  <div class="referenceItem" role="group" :title="title" :aria-label="title" tabindex="0"
    aria-keyshortcuts="Alt+ArrowLeft Alt+ArrowRight"
    @keydown.alt.left.stop.prevent="emit('move', index - 2)" @keydown.alt.right.stop.prevent="emit('move', index)">
    <slot />
    <button class="removeButton nodrag nopan" type="button" :aria-label="`删除引用 ${index}`"
      title="删除引用" @pointerdown.stop @mousedown.stop @dblclick.stop @click.stop="emit('remove')">
      <icon-x :size="12" />
    </button>
    <span class="indexBadge" aria-hidden="true">{{ index }}</span>
    <div v-if="video" class="videoInfo" aria-hidden="true">
      <icon-player-play :size="12" /><span v-if="duration">{{ duration }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { IconX, IconPlayerPlay } from "@tabler/icons-vue";
defineProps<{ index: number; title: string; video?: boolean; duration?: string }>();
const emit = defineEmits<{ remove: []; move: [to: number] }>();
</script>

<style lang="scss" scoped>
.referenceItem {
  position: relative;
  display: grid;
  place-items: center;
  flex-shrink: 0;
  box-sizing: border-box;
  width: 48px;
  height: 48px;
  overflow: hidden;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  box-shadow: none;
  color: var(--uiTextSecondary);
  cursor: grab;
  user-select: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:active {
    cursor: grabbing;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  :deep(.preview) {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .removeButton {
    display: grid;
    place-items: center;
    min-width: 0;
    min-height: 0;
    border: 0;
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    cursor: pointer;
    &:hover { background: var(--uiDangerTint); color: var(--uiDangerText); }
    position: absolute;
    top: 2px;
    right: 2px;
    width: 18px;
    height: 18px;
    padding: 0;
    margin: 0;
    border-radius: var(--uiRadiusFull);
  }

  .indexBadge {
    position: absolute;
    top: 2px;
    left: 2px;
    min-width: 14px;
    padding: 0 3px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 9px;
    line-height: 14px;
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .videoInfo {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace2);
    padding: 2px 3px;
    background: color-mix(in oklch, var(--uiBgElevated) 85%, transparent);
    color: var(--uiTextPrimary);
    font-size: 9px;
    line-height: 12px;
    font-variant-numeric: tabular-nums;
  }
}
</style>
