<template>
  <referenceTile :title="title" :index="index" :duration="duration" :video="item.dataType === 'VIDEO' && !!previewUrl && !previewError"
    @remove="emit('remove')" @move="emit('move', $event)" @keydown.enter.self.stop.prevent="imageRef?.showPreview()" @keydown.space.self.stop.prevent="imageRef?.showPreview()">
    <el-image
      v-if="item.dataType === 'IMAGE' && previewUrl && !previewError"
      ref="imageRef"
      class="preview"
      :src="previewUrl"
      :previewSrcList="[previewUrl]"
      previewTeleported
      fit="cover"
      :alt="`预览引用 ${index}`"
      draggable="false"
      @click.stop
      @error="mediaError" />
    <mediaPreview kind="video" thumbnail
      v-else-if="item.dataType === 'VIDEO' && previewUrl && !previewError"
      class="preview"
      :src="previewUrl"
      aria-hidden="true"
      @loadedmetadata="readDuration"
      @loadeddata="readVideoPreview"
      @error="mediaError" />
    <component v-else :is="itemIcon" class="typeIcon" :size="21" aria-hidden="true" />
  </referenceTile>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import mediaPreview from "@coda/canvas/mediaPreview";
import referenceTile from "@coda/canvas/referenceTile";
import { ElImage } from "element-plus";
import { IconFileText, IconPhoto, IconVideo, IconMusic } from "@tabler/icons-vue";
import { useNodeFiles } from "@coda/nodes-scaffold/workspaceFiles";
import type { NodeInputValue } from "@coda/nodes-scaffold/values";

const props = defineProps<{ item: NodeInputValue; index: number }>();
const emit = defineEmits<{ move: [index: number]; remove: []; preview: [url: string]; duration: [seconds: number] }>();
const imageRef = ref<InstanceType<typeof ElImage>>();
const previewError = ref("");
const duration = ref("");
const videoThumbnail = ref("");
const media = computed(() => props.item.value !== undefined && (props.item.dataType === "IMAGE" || props.item.dataType === "VIDEO") ? { ...props.item.value } : undefined);
const itemIcon = computed(() => props.item.dataType === "IMAGE" ? IconPhoto : props.item.dataType === "VIDEO" ? IconVideo : props.item.dataType === "AUDIO" ? IconMusic : IconFileText);
const title = computed(() => {
  const content = props.item.value === undefined ? "暂无内容" : props.item.dataType === "STRING" ? props.item.value : props.item.dataType === "FILE" ? props.item.value.url.split(/[\\/]/).pop() || "文件" : props.item.dataType === "VIDEO" ? "视频" : props.item.dataType === "AUDIO" ? "音频" : "图片";
  return `引用 ${props.index}：${content}${previewError.value ? `（${previewError.value}）` : ""}`;
});

watch(media, () => {
  previewError.value = "";
  duration.value = "";
  videoThumbnail.value = "";
});
const { useFileUrl } = useNodeFiles();
const previewUrl = useFileUrl(media, error => {
  previewError.value = error instanceof Error ? error.message : "读取引用文件失败";
});

watch([previewUrl, previewError, videoThumbnail], ([url, error, thumbnail]) => {
  emit("preview", error ? "" : props.item.dataType === "VIDEO" ? thumbnail : url);
}, { immediate: true });

function mediaError() {
  previewError.value = props.item.dataType === "VIDEO" ? "无法预览该视频" : "无法预览该图片";
}

function readVideoPreview(event: Event) {
  const video = event.currentTarget as HTMLVideoElement;
  if (video.currentSrc !== previewUrl.value || !video.videoWidth || !video.videoHeight) return;
  const canvas = document.createElement("canvas");
  const scale = 96 / Math.max(video.videoWidth, video.videoHeight);
  canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
  canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
  const context = canvas.getContext("2d");
  if (!context) return;
  context.drawImage(video, 0, 0, canvas.width, canvas.height);
  videoThumbnail.value = canvas.toDataURL("image/webp");
}

function readDuration(event: Event) {
  const seconds = (event.currentTarget as HTMLVideoElement).duration;
  if (!Number.isFinite(seconds) || seconds <= 0) return;
  const totalSeconds = Math.floor(seconds);
  duration.value = `${Math.floor(totalSeconds / 60)}:${String(totalSeconds % 60).padStart(2, "0")}`;
  emit("duration", Math.max(1, Math.round(seconds)));
}
</script>
