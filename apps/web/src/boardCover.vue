<template>
  <img v-if="url && image" class="boardCover" :src="url" alt="" draggable="false" loading="lazy" decoding="async">
  <video v-else-if="url" class="boardCover" :src="url + '#t=0.1'" muted playsinline preload="metadata" tabindex="-1" />
  <icon-vector v-else :size="40" stroke="1.25" />
</template>

<script setup lang="ts">
import { onScopeDispose, ref } from "vue";
import { IconVector } from "@tabler/icons-vue";
import { loadBoard, sourceBlob } from "./board";

const props = defineProps<{ space: string; id: string }>();
const url = ref("");
const image = ref(false);
let disposed = false;

// 取画布里的第一张图片，没有图片时用第一段视频的画面。
async function load() {
  const board = await loadBoard([props.space, props.id]);
  const blobs = board?.nodes.map(node => sourceBlob(node.data!)) ?? [];
  const picture = blobs.find(blob => blob?.type.startsWith("image/"));
  const blob = picture ?? blobs.find(blob => blob?.type.startsWith("video/"));
  if (!blob || disposed) return;
  image.value = !!picture;
  url.value = URL.createObjectURL(blob);
}
// 封面读不出来不影响打开画布，继续显示图标。
void load().catch(() => {});
onScopeDispose(() => {
  disposed = true;
  if (url.value) URL.revokeObjectURL(url.value);
});
</script>

<style scoped lang="scss">
.boardCover {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
  pointer-events: none;
}
</style>
