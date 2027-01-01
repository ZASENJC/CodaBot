<template>
  <modalDialog
    :modelValue="Boolean(status)"
    title="关联设置"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) store.settingsId.value = ''; }">
    <div v-if="status" class="settings">
      <p class="pathLine" dir="ltr" :title="status.binding.localDirectory">{{ status.binding.localDirectory }} ↔ {{ status.hostAlias }}:{{ status.binding.remotePath }}</p>

      <div class="block">
        <span class="blockTitle"><icon-git-commit :size="15" aria-hidden="true" />同步</span>
        <p class="hint">两边交换 Git 提交，点了才传；没提交的改动不会传。</p>
      </div>

      <div class="block">
        <span class="blockTitle"><icon-plug-connected :size="15" aria-hidden="true" />联调</span>
        <p class="hint">远端在这台电脑上跑命令前，自动带上它刚改的文件（没提交的也带）。带哪些：</p>
        <filterEditor v-model="filter" />
        <checkBox v-model="limits.enabled" class="checkRow">一次要带的太多时先停下问我</checkBox>
        <div v-if="limits.enabled" class="limitGrid">
          <label class="limitItem">新增或变更文件数<input v-model.number="limits.addFiles" class="fieldInput" type="number" min="1" aria-label="新增文件数上限" /></label>
          <label class="limitItem">新增体积（MiB）<input v-model.number="addMib" class="fieldInput" type="number" min="1" aria-label="新增体积上限" /></label>
          <label class="limitItem">删除文件数<input v-model.number="limits.deleteFiles" class="fieldInput" type="number" min="1" aria-label="删除文件数上限" /></label>
          <label class="limitItem">删除占比（%）<input v-model.number="deletePercent" class="fieldInput" type="number" min="1" max="100" aria-label="删除占比上限" /></label>
        </div>
      </div>

      <div class="block">
        <span class="blockTitle"><icon-hammer :size="15" aria-hidden="true" />同步并在本地构建</span>
        <presetEditor v-model="presets" />
      </div>

      <p v-if="error" class="notice danger" role="alert">{{ error }}</p>

      <div class="block dangerBlock">
        <span class="blockTitle">解除关联</span>
        <p class="hint">两边不再同步、也不能联调，本机和远端的文件都不动；回收站会一并清空。之后可以重新关联。</p>
        <button type="button" class="chip danger" :disabled="deleting" @click="removeBinding">{{ confirmingDelete ? "确认解除（不删文件）" : "解除关联" }}</button>
      </div>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="store.settingsId.value = ''">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="saving" :disabled="!canSave" @click="save">保存</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { IconGitCommit, IconHammer, IconPlugConnected } from "@tabler/icons-vue";
import type { HarnessSyncBuildPreset, HarnessSyncFilter, HarnessSyncLimits } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import filterEditor from "./filterEditor.vue";
import presetEditor from "./presetEditor.vue";
import { deleteBinding, syncErrorText, updateBinding } from "./syncApi";
import { ruleProblems } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const { toast, components: { modalDialog, actionButton, checkBox } } = useHost();
const store = useSyncStore();

const status = computed(() => store.bindings.value[store.settingsId.value]);
const filter = ref<HarnessSyncFilter>({ mode: "gitignore" });
const limits = reactive<HarnessSyncLimits>({ enabled: true, addFiles: 2000, addBytes: 0, deleteFiles: 200, deleteRatio: 0.05 });
const presets = ref<HarnessSyncBuildPreset[]>([]);
const saving = ref(false);
const deleting = ref(false);
const confirmingDelete = ref(false);
const error = ref("");

const mib = 1024 * 1024;
const addMib = computed({
  get: () => Math.round(limits.addBytes / mib),
  set: value => { limits.addBytes = Math.max(1, Math.round(Number(value) || 1)) * mib; },
});
const deletePercent = computed({
  get: () => Math.round(limits.deleteRatio * 100),
  set: value => { limits.deleteRatio = Math.min(1, Math.max(0.01, (Number(value) || 1) / 100)); },
});

// 只在打开另一个绑定时载入表单，避免事件刷新覆盖正在编辑的内容。
watch(() => store.settingsId.value, id => {
  const current = store.bindings.value[id];
  confirmingDelete.value = false;
  error.value = "";
  if (!current) return;
  filter.value = JSON.parse(JSON.stringify(current.binding.filter)) as HarnessSyncFilter;
  Object.assign(limits, current.binding.limits);
  presets.value = current.binding.buildPresets.map(item => ({ ...item }));
}, { immediate: true });

const cleanPresets = computed(() => presets.value.map(item => ({ ...item, name: item.name.trim(), command: item.command.trim() })).filter(item => item.name || item.command));
const canSave = computed(() => {
  if (saving.value || !status.value) return false;
  if (filter.value.mode === "custom" && ruleProblems(filter.value.rules).length) return false;
  return cleanPresets.value.every(item => item.name && item.command);
});

function cleanFilter(): HarnessSyncFilter {
  const next = { ...filter.value };
  if (next.mode === "custom") next.rules = (next.rules ?? []).map(item => item.trimEnd()).filter(item => item.trim());
  return next;
}

async function save() {
  if (!status.value || !canSave.value) return;
  saving.value = true;
  error.value = "";
  try {
    const result = await updateBinding(status.value.binding.bindingId, { filter: cleanFilter(), limits: { ...limits }, buildPresets: cleanPresets.value });
    store.apply(result);
    toast.success("关联设置已保存");
    store.settingsId.value = "";
  } catch (failure) {
    error.value = syncErrorText(failure, "保存失败");
  } finally {
    saving.value = false;
  }
}

async function removeBinding() {
  if (!status.value) return;
  if (!confirmingDelete.value) { confirmingDelete.value = true; return; }
  deleting.value = true;
  try {
    const id = status.value.binding.bindingId;
    await deleteBinding(id);
    store.remove(id);
    toast.success("已解除关联，文件都没有动");
  } catch (failure) {
    error.value = syncErrorText(failure, "解除关联失败");
  } finally {
    deleting.value = false;
    confirmingDelete.value = false;
  }
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.settings {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: 66vh;
  overflow-y: auto;
}

.pathLine {
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.block { display: flex; flex-direction: column; gap: var(--uiSpace6); }
.blockTitle { display: flex; align-items: center; gap: var(--uiSpace6); color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 600; }
.hint { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.settings .checkRow { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.limitGrid { display: grid; grid-template-columns: 1fr 1fr; gap: var(--uiSpace8); }
.limitItem { display: flex; flex-direction: column; gap: var(--uiSpace4); color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.fieldInput { @include fieldInput; }
.notice { @include noticeBox("Danger"); margin: 0; }
.dangerBlock { padding-top: var(--uiSpace8); }
.chip { @include chipButton; align-self: flex-start; }
</style>
