<template>
  <transition name="galleryView" mode="out-in">
    <div v-if="mode === 'film'" key="film" class="galleryStage">
      <galleryCarousel :items="items" :labels="labels" :disabled="disabled" :busy="busy" @open="emit('open', $event)" @create="emit('create')"
        @rename="emit('rename', $event)" @remove="emit('remove', $event)" @menu="(event, item) => emit('menu', event, item)">
        <template #cover="{ item }"><slot name="cover" :item="item" /></template>
      </galleryCarousel>
    </div>
    <galleryGrid v-else key="grid" class="galleryColumns" :items="items" :labels="labels" :disabled="disabled" :busy="busy" @open="emit('open', $event)" @create="emit('create')"
      @rename="emit('rename', $event)" @remove="emit('remove', $event)" @menu="(event, item) => emit('menu', event, item)">
      <template #cover="{ item }"><slot name="cover" :item="item" /></template>
    </galleryGrid>
  </transition>
</template>

<script setup lang="ts" generic="T extends GalleryItem">
import galleryCarousel from "./galleryCarousel.vue";
import galleryGrid from "./galleryGrid.vue";
import type { GalleryItem, GalleryLabels, GalleryMode } from "./galleryTypes";

// 桌面 Work 首页的画布工程与独立 Web 的画布共用。外层须是定位容器，顺序、菜单与读写由宿主处理。
defineProps<{ mode: GalleryMode; items: T[]; labels: GalleryLabels; disabled?: boolean; busy?: boolean }>();
const emit = defineEmits<{ open: [item: T]; create: []; rename: [item: T]; remove: [item: T]; menu: [event: MouseEvent, item: T] }>();
</script>

<style scoped lang="scss">
.galleryStage {
  position: absolute;
  inset: calc(var(--uiSpace64) + var(--windowInsetTop, 0px)) max(clamp(12px, 3cqw, 40px), var(--modeSwitchRailOffset, 0px)) var(--uiSpace64);
  z-index: 1;
  display: grid;
  place-items: center;
}

.galleryColumns { z-index: 1; }

.galleryView-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo); }
.galleryView-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit); }
.galleryView-enter-from, .galleryView-leave-to { opacity: 0; }
</style>
