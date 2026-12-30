<template>
  <div class="gallerySwitch" role="group" :aria-label="label">
    <button
      v-for="option in options"
      :key="option.value"
      type="button"
      class="modeButton"
      :class="{ active: mode === option.value }"
      :aria-label="option.label"
      :aria-pressed="mode === option.value"
      :title="option.label"
      @click="mode = option.value">
      <component :is="option.icon" :size="18" aria-hidden="true" />
    </button>
  </div>
</template>

<script setup lang="ts">
import type { Component } from "vue";
import { IconCarouselHorizontal, IconLayoutBoard } from "@tabler/icons-vue";
import type { GalleryMode } from "./galleryTypes";

defineProps<{ label: string }>();
const mode = defineModel<GalleryMode>({ required: true });
const options: { value: GalleryMode; label: string; icon: Component }[] = [
  { value: "grid", label: "排列", icon: IconLayoutBoard },
  { value: "film", label: "幻灯片", icon: IconCarouselHorizontal },
];
</script>

<style scoped lang="scss">
// 独立胶囊（规范 §11.2）：当前方式用 fillStrong 底板，位置由使用方决定。
.gallerySwitch {
  display: flex;
  gap: var(--uiSpace2);
  box-sizing: border-box;
  height: 40px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  .modeButton {
    display: grid;
    place-items: center;
    width: 32px;
    min-width: 0;
    height: 32px;
    min-height: 0;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
    &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  }
}
</style>
