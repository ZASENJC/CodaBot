<template>
  <div class="thumbnailItem" :class="{ fileAttachment: !isMedia }">
    <template v-if="isText">
      <button class="textAttachmentButton" type="button" :title="name" :aria-label="`预览 ${name}`" @click="emit('text')">
        <icon-file-text :size="18" />
        <span>{{ name }}</span>
      </button>
      <actionButton v-if="restorable" class="restoreAttachment" compactTouch :disabled="disabled" @click="emit('restore')">还原到输入框</actionButton>
    </template>
    <button
      v-else-if="mimeType.startsWith('image/')"
      class="thumbnailImage"
      type="button"
      :title="name"
      :aria-label="`打开并编辑 ${name}`"
      :disabled="!thumbnailUrl"
      @click="emit('image')">
      <img v-if="thumbnailUrl && !imageError" class="attachmentThumbImg" :src="thumbnailUrl" :alt="name" @error="imageError = true" />
      <icon-photo v-else :size="20" aria-hidden="true" />
    </button>
    <button v-else-if="mimeType.startsWith('video/')" class="thumbnailButton" type="button" :title="name" :aria-label="`预览 ${name}`" :disabled="!thumbnailUrl" @click="emit('video')">
      <video v-if="thumbnailUrl" :src="thumbnailUrl" preload="metadata" muted playsinline aria-hidden="true" />
      <icon-video class="videoIcon" :size="16" />
    </button>
    <button v-else-if="mimeType.startsWith('audio/')" class="thumbnailButton" type="button" :title="name" :aria-label="`播放 ${name}`" :disabled="!thumbnailUrl" @click="emit('audio')">
      <icon-music :size="18" aria-hidden="true" />
    </button>
    <button
      v-else-if="canPreviewDoc"
      class="textAttachmentButton"
      type="button"
      :title="name"
      :aria-label="`预览 ${name}`"
      @click="emit('document')">
      <icon-file-text :size="18" />
      <span>{{ name }}</span>
    </button>
    <div v-else class="fileAttachmentCard" :title="name"><icon-file-text :size="18" /><span>{{ name }}</span></div>
    <actionButton v-if="removable" class="removeAttachment" variant="secondary" iconOnly compactTouch :disabled="disabled" :aria-label="`移除 ${name}`" title="移除附件" @click="emit('remove')"><icon-x :size="10" aria-hidden="true" /></actionButton>
    <slot />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconFileText, IconMusic, IconPhoto, IconVideo, IconX } from "@tabler/icons-vue";
import actionButton from "@coda/ui/actionButton";

const props = defineProps<{
  name: string;
  mimeType: string;
  thumbnailUrl: string;
  canPreviewDoc: boolean;
  restorable?: boolean;
  removable?: boolean;
  disabled?: boolean;
}>();
const emit = defineEmits<{
  text: [];
  image: [];
  video: [];
  audio: [];
  document: [];
  remove: [];
  restore: [];
}>();
const isText = computed(() => props.mimeType === "text/plain");
const isMedia = computed(() => /^(image|video|audio)\//.test(props.mimeType));
const imageError = ref(false);
watch(() => props.thumbnailUrl, () => { imageError.value = false; });
</script>

<style scoped lang="scss">
.thumbnailItem {
  position: relative;
  flex-shrink: 0;
  width: 38px;
  height: 38px;

  &.fileAttachment {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    width: min(160px, 100%);
    height: auto;
    padding: var(--uiSpace6) var(--uiSpace8);
    box-sizing: border-box;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    box-shadow: none;

    .textAttachmentButton,
    .fileAttachmentCard {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      width: 100%;
      padding: 0;
      border: none;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontLabel);
      &.textAttachmentButton {
        cursor: pointer;
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }

      svg { flex-shrink: 0; color: var(--uiBrandText); }
      span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    }

    .restoreAttachment { height: 20px; margin: 2px 0 0 24px; padding: 0; font-size: var(--uiFontCaption); }
  }

  .thumbnailButton,
  .thumbnailImage {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    padding: 0;
    overflow: hidden;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    box-shadow: none;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }

    .attachmentThumbImg,
    video {
      width: 100%;
      height: 100%;
      object-fit: cover;
    }

    .videoIcon {
      position: absolute;
      right: 3px;
      bottom: 3px;
      color: var(--uiBgFixedWhite);
      filter: drop-shadow(0 1px 2px var(--uiScrimStrong));
    }
  }

  .removeAttachment.actionButton {
    position: absolute;
    top: -5px;
    right: -5px;
    width: 16px;
    height: 16px;
    margin: 0;
    padding: 0;
    opacity: 0;
    pointer-events: none;
  }

  &:hover .removeAttachment.actionButton,
  &:focus-within .removeAttachment.actionButton {
    opacity: 1;
    pointer-events: auto;
  }

  &:hover .removeAttachment.actionButton:disabled,
  &:focus-within .removeAttachment.actionButton:disabled {
    opacity: 0.4;
  }

}
</style>
