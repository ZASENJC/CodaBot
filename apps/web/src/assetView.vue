<template>
  <div class="assetView nodrag nowheel">
    <img v-if="blob.type.startsWith('image/')" :src="url" alt="参考图" draggable="false">
    <template v-else>
      <video v-if="blob.type.startsWith('video/')" :src="url" controls playsinline preload="metadata" />
      <audio v-else :src="url" controls preload="metadata" />
      <a v-if="name" :href="url" :download="fileName" aria-label="下载生成结果" title="下载生成结果"><icon-download /></a>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconDownload } from "@tabler/icons-vue";

const props = defineProps<{ blob: Blob; name?: string }>();
const url = ref("");
const fileName = computed(() => {
  const extension = props.blob.type === "audio/mpeg" ? "mp3" : props.blob.type.split("/")[1];
  return `${props.name}.${extension}`;
});
watch(() => props.blob, (blob, _, cleanup) => {
  const address = URL.createObjectURL(blob);
  url.value = address;
  cleanup(() => URL.revokeObjectURL(address));
}, { immediate: true });
</script>
