<template>
  <popoverPanel v-model:visible="open" :disabled="disabled" trigger="click" placement="top-end" :width="264" :offset="10" :popperStyle="{ padding: 'var(--uiSpace6)' }" popperClass="botPermissionPopper" panelLabel="权限模式">
    <template #reference>
      <actionButton
        class="permissionButton"
        :class="mode"
        iconOnly
        compactTouch
        :disabled="disabled"
        :aria-label="summary"
        :title="summary"
        :aria-busy="saving">
        <!-- 18px 时盾牌外沿约 15px、线宽 1.5px，与旁边的上下文用量圆环一致。 -->
        <component :is="icons[mode]" :size="18" aria-hidden="true" />
      </actionButton>
    </template>
    <div v-if="external && access" class="permissionMenu" :aria-busy="loading">
      <strong class="groupName">{{ kernelLabels[external] }} 权限</strong>
      <span v-if="loading || issue" class="groupName" role="status">{{ issue || "读取内核选项…" }}</span>
      <button v-for="item in catalog?.modes" :key="item.key" type="button" class="permissionOption"
        :aria-pressed="item.key === selected" :disabled="saving" @click="pickNative(item)">
        <span class="optionText">{{ item.name }}</span>
        <icon-check v-if="item.key === selected" :size="16" />
      </button>
      <strong class="groupName">Coda 工具授权</strong>
      <button v-for="item in toolModes" :key="item.label" type="button" class="permissionOption"
        :aria-pressed="item.full === access.choice.value.full" :disabled="saving" @click="pickTools(item.full)">
        <span class="optionText"><strong>{{ item.label }}</strong><span>{{ item.detail }}</span></span>
        <icon-check v-if="item.full === access.choice.value.full" :size="16" />
      </button>
    </div>
    <div v-else class="permissionMenu" role="radiogroup" aria-label="权限模式" @mouseleave="activeOption = undefined">
      <strong class="groupName">{{ override ? "当前角色权限" : "Coda 默认权限" }}</strong>
      <button
        v-for="item in permissionModes"
        :key="item"
        type="button"
        role="radio"
        class="permissionOption"
        :class="[item, { active: activeOption === item }]"
        :aria-checked="item === mode"
        :disabled="saving"
        @mouseenter="activeOption = item"
        @focus="activeOption = item"
        @click="choose(item)">
        <component :is="icons[item]" class="optionIcon" :size="16" aria-hidden="true" />
        <span class="optionText">
          <strong>{{ permissionModeLabels[item].label }}</strong>
          <span>{{ permissionModeLabels[item].description }}</span>
        </span>
        <icon-check v-if="item === mode" class="optionCheck" :size="16" aria-hidden="true" />
      </button>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { computed, inject, ref, watch } from "vue";
import type { ClientKernelCatalog, ClientKernelChoice } from "@coda/contracts/clientPolicy";
import { conversationAccess, permissionRule, syncPermissions } from "@/stores/permissions";
import { kernelLabels, readKernelCatalog } from "./kernelMenu";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { IconCheck, IconShieldCheck, IconShieldOff, IconShieldQuestion } from "@tabler/icons-vue";
import { parsePermissionMode, permissionModeLabels, permissionModes, type PermissionMode } from "@coda/bot";
import actionButton from "@/components/ui/actionButton.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import { toast } from "@/components/ui/toast";
import { saveSettings, settings } from "@/stores/settings";
import { errorMessage } from "./botState";

const { disabled } = defineProps<{ disabled: boolean }>();
const icons = { auto: IconShieldCheck, ask: IconShieldQuestion, full: IconShieldOff };
const open = ref(false);
const saving = ref(false);
const activeOption = ref<PermissionMode>();
const access = inject(conversationAccess, undefined);
const external = computed(() => access?.kernel.value);
const file = computed(() => access?.file.value ?? "");
const override = computed(() => file.value && permissionRule("bot", file.value) !== "inherit");
const mode = computed(() => {
  if (external.value) return access?.choice.value.full ? "full" : "auto";
  return parsePermissionMode(override.value ? permissionRule("bot", file.value) : settings.value.botPermissionMode);
});
const toolModes = [
  { full: false, label: "智能允许", detail: "敏感操作按需询问" },
  { full: true, label: "完全访问", detail: "本对话已开放的 Coda 工具免普通审批" },
];
const summary = computed(() => external.value
  ? "Coda 工具授权：" + (access?.choice.value.full ? "完全访问" : "智能允许")
  : "权限：" + permissionModeLabels[mode.value].label);
const loading = ref(false);
const issue = ref("");
const catalog = ref<ClientKernelCatalog>();
const selected = computed(() => access?.choice.value.nativeMode ?? catalog.value?.mode);

watch(file, value => {
  if (value) void syncPermissions().catch(error => toast.error(errorMessage(error, "读取权限失败")));
}, { immediate: true });
watch([open, external, file], async ([visible, localKernel, sessionFile], _, onCleanup) => {
  issue.value = "";
  loading.value = false;
  catalog.value = undefined;
  if (!visible || !sessionFile) return;
  if (!localKernel) {
    await syncPermissions().catch(error => toast.error(errorMessage(error, "读取权限失败")));
    return;
  }
  const controller = new AbortController();
  onCleanup(() => controller.abort());
  loading.value = true;
  try {
    const value = await readKernelCatalog({ sessionFile, localKernel }, AbortSignal.any([controller.signal, AbortSignal.timeout(23000)]));
    if (!controller.signal.aborted) catalog.value = value;
  } catch (error) {
    if (!controller.signal.aborted) issue.value = errorMessage(error, "读取内核选项失败");
  } finally {
    if (!controller.signal.aborted) loading.value = false;
  }
});

async function pickNative(item: ClientKernelChoice) {
  if (!access || access.locked.value || selected.value === item.key) return;
  const choice = access.choice.value;
  const accepted = await confirmDialog.confirm("将在下一轮使用内核权限「" + item.name + "」。", "调整内核权限", { type: "warning" }).catch(() => false);
  if (!accepted || access.choice.value !== choice || access.locked.value) return;
  choice.nativeMode = item.key === catalog.value?.mode ? undefined : item.key;
  open.value = false;
}

async function pickTools(full: boolean) {
  if (!access || access.locked.value || access.choice.value.full === full) return;
  const choice = access.choice.value;
  if (full && !await confirmDialog.confirm("本对话调用已授权的 Coda 工具时将跳过普通审批。", "开启工具完全访问", { type: "warning" }).catch(() => false)) return;
  if (access.choice.value !== choice || access.locked.value) return;
  choice.full = full;
  open.value = false;
}

watch(open, visible => {
  if (!visible) activeOption.value = undefined;
});

async function choose(value: PermissionMode) {
  open.value = false;
  if (value === mode.value || saving.value) return;
  saving.value = true;
  try {
    if (override.value) await syncPermissions({ kind: "bot", key: file.value, value });
    else await saveSettings(() => ({ botPermissionMode: value }));
  } catch (error) {
    toast.error(errorMessage(error, "切换权限失败，请重试"));
  } finally {
    saving.value = false;
  }
}
</script>

<style lang="scss">
.agentConversation .messageInput .senderActions .permissionButton {
  width: 28px;
  height: 28px;
  flex-shrink: 0;
  margin: 0;
  padding: 0;
  border-radius: var(--uiRadiusFull);
  color: var(--uiTextSecondary);

  &.full { color: var(--uiWarningIcon); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）。
  @media (max-width: 640px) {
    :where(:root:not(.moduleSplit)) & { width: 40px; height: 40px; }
  }

  @container codaPane (max-width: 640px) {
    width: 40px;
    height: 40px;
  }
}

.botPermissionPopper .permissionMenu {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  .groupName { padding: var(--uiSpace8); color: var(--uiTextSecondary); font-size: var(--uiFontCaption); }

  .permissionOption {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    width: 100%;
    padding: var(--uiSpace8);
    border: none;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &[aria-checked="true"] { background: var(--uiFillSubtle); }
    &.active:not(:disabled) { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; }
    &:disabled { opacity: 0.5; cursor: default; }

    .optionIcon { flex-shrink: 0; margin-top: 2px; color: var(--uiTextSecondary); }
    &.full .optionIcon { color: var(--uiWarningIcon); }
    .optionCheck { flex-shrink: 0; margin-top: 2px; color: var(--uiBrand); }

    .optionText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      strong { font-size: var(--uiFontBody); font-weight: 500; }
      span { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); line-height: 1.5; }
    }
  }
}
</style>
