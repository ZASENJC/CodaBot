<template>
  <div class="textContent" :class="{ empty }">
    <slot name="error" />
    <div v-if="!empty && ready" class="textPreview nopan nowheel" aria-label="文本内容">
      <slot />
    </div>
    <button type="button" class="editButton nodrag nopan" :disabled="disabled" @dblclick.stop @click.stop="emit('edit')">
      <icon-edit :size="16" />编辑
    </button>
  </div>
</template>

<script setup lang="ts">
import { IconEdit } from "@tabler/icons-vue";
defineProps<{ empty: boolean; ready: boolean; disabled?: boolean }>();
const emit = defineEmits<{ edit: [] }>();
</script>

<style scoped lang="scss">
.textContent {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: calc(110px * var(--nodeCardScale, 1));

  &.empty {
    align-items: center;
    justify-content: center;

    .editButton {
      margin: 0;
    }
  }

  .textPreview {
    flex: 1;
    min-height: calc(110px * var(--nodeCardScale, 1));
    max-height: var(--nodeMediaMaxHeight, 240px);
    overflow: auto;
    overflow-wrap: anywhere;
    user-select: none;
  }

  .editButton {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 0 12px;
    min-height: 32px;
    cursor: pointer;
    font: inherit;
    color: var(--uiTextPrimary);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    &:hover, &:focus-visible { background: var(--uiFillDefault); }
    &:disabled { color: var(--uiTextDisabled); cursor: default; }
    margin-top: auto;
    margin-left: auto;
  }
}
</style>
