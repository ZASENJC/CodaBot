<template>
  <modalDialog
    :modelValue="true"
    class="workDialog"
    title="本地项目设置"
    width="560px"
    :showClose="!busy"
    :closeOnClickModal="false"
    :closeOnPressEscape="!busy"
    @close="emit('close')">
    <div class="projectSettings">
      <label class="nameField">
        项目名称
        <textInput v-model="name" autofocus :disabled="busy" aria-label="项目名称" @keydown.enter="save" />
      </label>
      <div class="locationHeader">
        <span>项目位置</span>
        <actionButton variant="secondary" size="small" :disabled="busy" @click="choose()">
          <icon-folder-plus :size="15" aria-hidden="true" />
          添加文件夹
        </actionButton>
      </div>
      <ul class="folders">
        <li v-for="(directory, index) in directories" :key="directory">
          <div class="folderInfo">
            <span class="folderName" dir="ltr">{{ projectBaseName(directory) }}</span>
            <span v-if="index === 0" class="primaryLabel">主要文件夹</span>
          </div>
          <span class="path" dir="ltr">{{ directory }}</span>
          <div class="folderActions">
            <actionButton v-if="index" size="small" :disabled="busy" @click="makePrimary(index)">设为主要文件夹</actionButton>
            <actionButton size="small" :disabled="busy" :aria-label="`更换文件夹 ${directory}`" @click="choose(index)">更换</actionButton>
            <actionButton
              v-if="directories.length > 1"
              size="small"
              :disabled="busy"
              :aria-label="`从项目移除 ${directory}`"
              @click="directories.splice(index, 1)">移除</actionButton>
          </div>
        </li>
      </ul>
      <p class="hint">从项目新建对话时使用主要文件夹。更换或移除文件夹不会移动或删除本地文件。</p>
    </div>
    <template #footer>
      <actionButton size="small" :disabled="busy" @click="emit('close')">取消</actionButton>
      <actionButton variant="ink" size="small" :disabled="!name.trim() || busy" :loading="saving" @click="save">保存</actionButton>
    </template>
  </modalDialog>
  <workspacePicker ref="picker" hideTrigger />
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconFolderPlus } from "@tabler/icons-vue";
import { projectBaseName } from "./format";
import { useHost, type HarnessProjectSettings, type WorkspacePickerHandle } from "./host";

const props = defineProps<{ original: HarnessProjectSettings; saving: boolean }>();
const emit = defineEmits<{ close: []; save: [settings: HarnessProjectSettings] }>();
const { toast, components: { actionButton, modalDialog, textInput, workspacePicker } } = useHost();
const name = ref(props.original.name);
const directories = ref([...props.original.directories]);
const picker = ref<WorkspacePickerHandle>();
const busy = computed(() => props.saving || picker.value?.selecting);

async function choose(index = directories.value.length) {
  const path = await picker.value?.chooseDirectory();
  if (!path || path === directories.value[index]) return;
  if (directories.value.includes(path)) {
    toast.info("这个文件夹已在项目中");
    return;
  }
  directories.value[index] = path;
}

function makePrimary(index: number) {
  const [folder] = directories.value.splice(index, 1);
  directories.value.unshift(folder);
}

function save(event: Event) {
  if (busy.value || !name.value.trim() || (event instanceof KeyboardEvent && event.isComposing)) return;
  emit("save", { name: name.value.trim(), directories: [...directories.value] });
}
</script>

<style scoped lang="scss">
.projectSettings {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: var(--uiSpace12);
  font-size: var(--uiFontBodySm);
  color: var(--uiTextPrimary);

  .nameField {
    display: grid;
    gap: var(--uiSpace8);
  }

  .locationHeader, .folderInfo, .folderActions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .locationHeader { justify-content: space-between; }

  .folders {
    display: grid;
    gap: var(--uiSpace8);
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 38vh;
    overflow-y: auto;

    li {
      padding: var(--uiSpace12);
      background: var(--uiFillSubtle);
      border-radius: var(--uiRadiusMd);
      overflow-wrap: anywhere;

      .folderName { font-weight: 600; }
      .primaryLabel {
        flex-shrink: 0;
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillStrong);
        font-size: var(--uiFontCaption);
      }
      .path {
        display: block;
        margin-top: var(--uiSpace4);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
        color: var(--uiTextSecondary);
        white-space: pre-wrap;
      }
      .folderActions {
        flex-wrap: wrap;
        justify-content: flex-end;
        margin-top: var(--uiSpace6);
      }
    }
  }

  .hint {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }
}
</style>
