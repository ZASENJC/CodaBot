<template>
  <div ref="container" class="assetView nodrag nopan nowheel">
    <mediaPreview :src="url" :kind="kind" :alt="alt" />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import mediaPreview from "@coda/canvas/mediaPreview";

const props = defineProps<{ blob: Blob; name?: string; alt?: string }>();
const container = ref<HTMLElement>();
const kind = computed(() => {
  if (props.blob.type.startsWith("image/")) return "image";
  return props.blob.type.startsWith("video/") ? "video" : "audio";
});
const url = ref("");
const fileName = computed(() => {
  const extension = props.blob.type === "audio/mpeg" ? "mp3" : props.blob.type.split("/")[1];
  return props.name ? `${props.name}.${extension}` : (props.blob as File).name;
});
watch(() => props.blob, (blob, _, cleanup) => {
  const address = URL.createObjectURL(blob);
  url.value = address;
  cleanup(() => URL.revokeObjectURL(address));
}, { immediate: true });
async function fullscreen() {
  const media = container.value?.querySelector("video, img");
  if (media) await media.requestFullscreen();
}
defineExpose({ url, fileName, fullscreen });
</script>
