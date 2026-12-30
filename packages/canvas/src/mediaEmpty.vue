<template>
  <div class="mediaEmpty" role="img" :aria-label="image ? '暂无生成图片' : audio ? '暂无生成音频' : '暂无生成视频'">
    <component :is="image ? IconPhotoAi : audio ? IconMusicBolt : IconCameraAi" :size="48" stroke="1.25" aria-hidden="true" />
  </div>
</template>

<script setup lang="ts">
import { IconCameraAi, IconMusicBolt, IconPhotoAi } from "@tabler/icons-vue";
defineProps<{ audio?: boolean; image?: boolean }>();
</script>

<style scoped lang="scss">
.mediaEmpty {
  display: grid;
  place-items: center;
  width: 100%;
  min-height: calc(144px * var(--nodeCardScale, 1));
  color: var(--uiTextTertiary);
  svg { width: 48px; height: 48px; stroke-width: 1.25; }
}
</style>
