<template>
  <transition name="selectionBar">
    <div v-if="selectedCards.length" class="selectionBar" role="toolbar" aria-label="多选操作">
      <span class="selectedCount" role="status">已选 {{ selectedCards.length }}</span>
      <actionButton iconOnly title="全选" aria-label="全选" :disabled="!unselected.length" @click="selectAll"><icon-checks :size="18" aria-hidden="true" /></actionButton>
      <dropdownMenu placement="top" menuLabel="移动到分组" @command="organize" @visibleChange="menuOpen = $event">
        <actionButton iconOnly title="移动到分组" aria-label="移动到分组" aria-haspopup="menu" :aria-expanded="menuOpen"><icon-folder-share :size="18" aria-hidden="true" /></actionButton>
        <template #dropdown>
          <dropdownItem v-for="folder in folders" :key="folder.id" :command="`move:${folder.id}`" :icon="IconFolder">
            <span class="folderName">{{ folder.name }}</span>
            <span class="folderCount">{{ folder.items.length }}</span>
          </dropdownItem>
          <dropdownItem command="newFolder" :icon="IconFolderPlus" :divided="folders.length > 0">新建分组</dropdownItem>
          <dropdownItem v-if="selectedCards.some(folderOf)" command="leaveFolder" :icon="IconFolderMinus">移出分组</dropdownItem>
        </template>
      </dropdownMenu>
      <actionButton iconOnly class="removeButton" :title="removable ? '删除' : '默认 Coda 无法删除'" aria-label="删除" :disabled="!removable" @click="emit('remove', selectedCards)"><icon-trash :size="18" aria-hidden="true" /></actionButton>
      <actionButton iconOnly title="退出多选" aria-label="退出多选" @click="clear"><icon-x :size="18" aria-hidden="true" /></actionButton>
    </div>
  </transition>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconChecks, IconFolder, IconFolderMinus, IconFolderPlus, IconFolderShare, IconTrash, IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import { toast } from "@/components/ui/toast";
import { bots, errorMessage, folderOf, folders, isDefaultBot, runFolderCommand, selectedCards } from "./botState";

// 多选操作条：有选中的卡牌时浮在输入框的位置，桌面卡牌栏与手机卡牌带共用。删除交给页面的删除弹窗。
// 全选不含默认 Coda（它无法删除），需要一起分组时单独点选。
const emit = defineEmits<{ remove: [files: string[]] }>();
const menuOpen = ref(false);
const unselected = computed(() => bots.value.filter(bot => !bot.isDefault && !selectedCards.value.includes(bot.file)));
const removable = computed(() => selectedCards.value.some(file => !isDefaultBot(file)));

function selectAll() {
  selectedCards.value = [...selectedCards.value, ...unselected.value.map(bot => bot.file)];
}

function clear() {
  selectedCards.value = [];
}

async function organize(command: unknown) {
  try {
    if (await runFolderCommand(String(command), selectedCards.value)) clear();
  } catch (error) {
    toast.error(errorMessage(error, "操作失败，请重试"));
  }
}
</script>

<style scoped lang="scss">
// 放在对话区里，贴着下方的卡牌栏居中。
.selectionBar {
  position: absolute;
  right: 0;
  bottom: var(--uiSpace10);
  left: 0;
  z-index: 1;
  display: flex;
  align-items: center;
  width: max-content;
  margin-inline: auto;
  height: 44px;
  box-sizing: border-box;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) { background: var(--uiBgElevated); }
  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  .selectedCount {
    padding: 0 var(--uiSpace12);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .actionButton {
    width: 36px;
    height: 36px;
    padding: 0;

    &.removeButton:not(:disabled) { color: var(--uiDangerText); }
  }
}

// 菜单弹层挂在 body 上，分组项样式写在顶层才能匹配到。
.folderName {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.folderCount {
  flex-shrink: 0;
  margin-left: auto;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}

.selectionBar-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
.selectionBar-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit); }
.selectionBar-enter-from, .selectionBar-leave-to { opacity: 0; transform: translateY(12px) scale(0.96); }

@media (prefers-reduced-motion: reduce) {
  .selectionBar-enter-active, .selectionBar-leave-active { transition: none; }
}
</style>
