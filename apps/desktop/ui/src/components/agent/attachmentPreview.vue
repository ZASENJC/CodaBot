<template>
  <attachmentTile
    v-bind="fileDataset(attachmentFile)"
    :name="attachment.name"
    :mimeType="attachment.mimeType"
    :thumbnailUrl="thumbnailUrl"
    :canPreviewDoc="canPreviewDoc"
    :removable="removable"
    :restorable="restorable"
    :disabled="disabled"
    @text="textPreviewVisible = true"
    @image="imageEditorOpen = true"
    @video="videoPreviewVisible = true"
    @audio="audioPreviewVisible = true"
    @document="openDocPreview"
    @remove="emit('remove')"
    @restore="emit('restore')">
    <modalDialog v-model="videoPreviewVisible" width="600px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-video /></span>
        <span :id="titleId" :class="titleClass">{{ attachment.name }}</span>
      </template>
      <video v-if="videoPreviewVisible" class="videoPreview" :src="thumbnailUrl" controls playsinline preload="metadata" />
    </modalDialog>
    <modalDialog v-model="audioPreviewVisible" width="420px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-music /></span>
        <span :id="titleId" :class="titleClass">{{ attachment.name }}</span>
      </template>
      <audio v-if="audioPreviewVisible" class="audioPreview" :src="thumbnailUrl" :aria-label="attachment.name" controls preload="metadata" />
    </modalDialog>
    <modalDialog v-model="textPreviewVisible" width="520px" alignCenter destroyOnClose>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge"><icon-file-text /></span>
        <span :id="titleId" :class="titleClass">{{ attachment.name }}</span>
      </template>
      <p v-if="textLoading || textError" class="dialogMessage" :role="textError ? 'alert' : 'status'">{{ textLoading ? '正在读取…' : textError }}</p>
      <pre v-else class="textPreview">{{ textContent }}</pre>
    </modalDialog>
    <imageEditor
      v-if="attachment.mimeType.startsWith('image/') && thumbnailUrl"
      v-model:open="imageEditorOpen"
      :src="thumbnailUrl"
      :alt="attachment.name"
      :title="attachment.name"
      :directory="effectiveDirectory"
      :sourcePath="attachment.file ? undefined : attachment.path"
      :mimeType="attachment.mimeType" />
  </attachmentTile>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useRoute } from "vue-router";
import { IconFileText, IconMusic, IconVideo } from "@tabler/icons-vue";
import { fileDataset, joinNativePath, type ResolvedDialogFile } from "@/lib/codaFiles";
import { canPreviewDocumentInDrawer } from "@/lib/docPreview";
import { useAgentScope } from "@/components/agent/scope";
import attachmentTile from "@coda/bot-ui/attachmentTile";
import imageEditor from "@/components/ui/imageEditor/index.vue";
import modalDialog from "@coda/ui/modalDialog";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import type { AgentAttachment } from "./types";
import { readTextAttachment } from "./textAttachments";

const props = defineProps<{ attachment: AgentAttachment; directory?: string; removable?: boolean; restorable?: boolean; disabled?: boolean }>();
const emit = defineEmits<{ remove: []; restore: [] }>();
const scope = useAgentScope();
const effectiveDirectory = computed(() => props.directory ?? scope.directory());
const attachmentFile = computed<ResolvedDialogFile | undefined>(() =>
  !props.attachment.file && props.directory && props.attachment.path
    ? {
        directory: props.directory,
        path: props.attachment.path,
        absolutePath: joinNativePath(props.directory, props.attachment.path),
      }
    : undefined,
);
const canPreviewDoc = computed(() =>
  Boolean(attachmentFile.value && scope.previewDocument && canPreviewDocumentInDrawer(props.attachment.name || props.attachment.path)),
);
function openDocPreview() {
  if (attachmentFile.value) scope.previewDocument?.(attachmentFile.value);
}
const textPreviewVisible = ref(false);
const textContent = ref("");
const textLoading = ref(false);
const textError = ref("");
const imageEditorOpen = ref(false);
const videoPreviewVisible = ref(false);
const audioPreviewVisible = ref(false);
const thumbnailUrl = ref("");
const route = useRoute();
watch(() => route.fullPath, () => {
  imageEditorOpen.value = false;
  videoPreviewVisible.value = false;
  audioPreviewVisible.value = false;
  textPreviewVisible.value = false;
});

watch(() => [props.directory, props.attachment.file, props.attachment.path, props.attachment.mimeType] as const, async ([directory, file, path, mimeType], _previous, onCleanup) => {
  imageEditorOpen.value = false;
  videoPreviewVisible.value = false;
  audioPreviewVisible.value = false;
  thumbnailUrl.value = "";
  if (!/^(image|video|audio)\//.test(mimeType)) return;
  let cancelled = false;
  let release = () => {};
  onCleanup(() => { cancelled = true; release(); });
  try {
    if (file) {
      const url = URL.createObjectURL(file);
      release = () => URL.revokeObjectURL(url);
      thumbnailUrl.value = url;
    } else if (directory) {
      const preview = useWorkspaceFiles(directory).acquireUrl(path, mimeType);
      release = preview.release;
      const url = await preview.url;
      if (!cancelled) thumbnailUrl.value = url;
    }
  } catch {
    if (!cancelled) thumbnailUrl.value = "";
  }
}, { immediate: true });

watch([textPreviewVisible, () => props.attachment, () => props.directory], async ([visible, attachment, directory], _previous, onCleanup) => {
  textContent.value = "";
  textError.value = "";
  textLoading.value = false;
  if (!visible || attachment.mimeType !== "text/plain") return;
  let cancelled = false;
  onCleanup(() => { cancelled = true; });
  textLoading.value = true;
  try {
    const text = await readTextAttachment(attachment, directory);
    if (!cancelled) textContent.value = text;
  } catch {
    if (!cancelled) textError.value = "无法读取文本附件，请重试";
  } finally {
    if (!cancelled) textLoading.value = false;
  }
});
</script>

<style scoped lang="scss">
.videoPreview {
  display: block;
  width: 100%;
  max-height: 60vh;
  border-radius: var(--uiRadiusMd);
}

.audioPreview {
  display: block;
  width: 100%;
}

.textPreview {
  margin: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  font: inherit;
}
</style>
