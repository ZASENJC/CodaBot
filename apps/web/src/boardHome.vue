<template>
  <section class="boardHome" aria-label="全部画布">
    <canvasGallery :mode="entries.length ? mode : 'grid'" :items="items" :labels="labels"
      @open="emit('open', $event.id)" @create="emit('create')" @rename="emit('rename', $event)" @remove="emit('remove', $event)" @menu="openMenu">
      <template #cover="{ item }"><boardCover :key="item.id" :space="space" :id="item.id" /></template>
    </canvasGallery>
    <div ref="menu" popover="auto" class="popupMenu" @contextmenu.prevent>
      <button @click="choose('open')"><icon-folder-open />打开画布</button>
      <button @click="choose('rename')"><icon-pencil />重命名</button>
      <button class="danger" @click="choose('remove')"><icon-trash />删除画布</button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconFolderOpen, IconPencil, IconTrash } from "@tabler/icons-vue";
import canvasGallery from "@coda/canvas/gallery";
import type { GalleryMode } from "@coda/canvas/galleryTypes";
import boardCover from "./boardCover.vue";
import type { BoardEntry } from "./board";

const props = defineProps<{ space: string; entries: BoardEntry[]; mode: GalleryMode }>();
const emit = defineEmits<{ open: [id: string]; create: []; rename: [entry: BoardEntry]; remove: [entry: BoardEntry] }>();
const labels = { noun: "画布", createHint: "新建画布", removeHint: "删除画布" };
const items = computed(() => props.entries.map(entry => ({
  ...entry, detail: `最近打开 ${new Date(entry.openedAt).toLocaleString("zh-CN", { hour12: false })}`,
})));
const menu = ref<HTMLElement>();
let target: BoardEntry | undefined;

function openMenu(event: MouseEvent, entry: BoardEntry) {
  if (!menu.value) return;
  target = entry;
  menu.value.showPopover();
  menu.value.style.left = Math.max(8, Math.min(event.clientX, innerWidth - menu.value.offsetWidth - 8)) + "px";
  menu.value.style.top = Math.max(8, Math.min(event.clientY, innerHeight - menu.value.offsetHeight - 8)) + "px";
}

function choose(action: "open" | "rename" | "remove") {
  menu.value?.hidePopover();
  if (!target) return;
  if (action === "open") emit("open", target.id);
  else if (action === "rename") emit("rename", target);
  else emit("remove", target);
}
</script>

<style scoped lang="scss">
.boardHome {
  // 首行卡片与固定顶栏之间多留一档间距。
  --windowInsetTop: calc(env(safe-area-inset-top, 0px) + var(--uiSpace16));
  position: relative;
  height: 100%;
  overflow: hidden;
  background: var(--uiBgApp);
}
</style>
