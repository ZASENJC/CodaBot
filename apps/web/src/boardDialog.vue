<template>
  <dialog ref="dialog" :aria-label="title" @close="finish(undefined)" @click.self="dialog?.close()">
    <form class="boardForm" @submit.prevent="submit">
      <strong>{{ title }}</strong>
      <input v-if="naming" ref="input" v-model="name" maxlength="60" aria-label="画布名称" enterkeyhint="done">
      <p v-else>“{{ name }}”里的节点、参考素材和生成结果会从这个浏览器中删除，无法恢复。</p>
      <div class="formActions">
        <button type="button" @click="dialog?.close()">取消</button>
        <button type="submit" class="confirm" :class="{ danger: !naming }" :disabled="!name.trim()">{{ naming ? "保存" : "删除" }}</button>
      </div>
    </form>
  </dialog>
</template>

<script setup lang="ts">
import { computed, nextTick, ref } from "vue";

const dialog = ref<HTMLDialogElement>();
const input = ref<HTMLInputElement>();
const naming = ref(true);
const name = ref("");
const title = computed(() => naming.value ? "重命名画布" : "删除画布");
let settle: ((value?: string) => void) | undefined;

function finish(value?: string) {
  settle?.(value);
  settle = undefined;
}

// 确认后返回名称，取消或关闭返回 undefined。
function ask(kind: "rename" | "remove", current: string) {
  finish();
  naming.value = kind === "rename";
  name.value = current;
  dialog.value?.showModal();
  void nextTick(() => input.value?.select());
  return new Promise<string | undefined>(resolve => { settle = resolve; });
}

function submit() {
  finish(name.value.trim());
  dialog.value?.close();
}
defineExpose({ ask });
</script>

<style scoped lang="scss">
.boardForm {
  display: grid;
  gap: 16px;
  width: min(345px, 86vw);
  padding: 20px;
  strong { font-size: var(--uiFontTitle); }
  p { margin: 0; color: var(--uiTextSecondary); overflow-wrap: anywhere; }
  input {
    width: 100%;
    height: 42px;
    padding: 0 14px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    &:focus-visible { outline: none; background: var(--uiFillStrong); }
  }
  .formActions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    button { padding: 0 16px; }
    .confirm {
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);
      &:hover { background: var(--uiInkFillPressed); }
      &.danger { background: var(--uiDangerTint); color: var(--uiDangerText); &:hover { background: var(--uiDangerTintHover); } }
      &:disabled { opacity: .4; }
    }
  }
}
</style>
