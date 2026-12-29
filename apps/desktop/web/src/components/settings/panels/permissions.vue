<template>
  <section class="permissionsPanel" :aria-busy="saving">
    <grantPanel v-if="section === 'grants' && visible" :disabled="false" :modelValue="{}" :callAction="permissionAction" />
    <template v-else-if="section === 'history'">
      <div class="permissionRow">
        <strong>本次运行的最近 100 条授权</strong>
        <actionButton @click="refresh">刷新</actionButton>
      </div>
      <div v-for="(event, index) in permissions.history" :key="index" class="permissionRow">
        <span>{{ event.source }} · {{ event.tool }}<small>{{ new Date(event.time).toLocaleString() }}</small></span>
        <span>{{ event.result }}<small>{{ event.basis }}</small></span>
      </div>
    </template>
    <template v-else-if="!section">
      <template v-if="appProduct === 'bot' || appProduct === 'work'">
        <h3>Coda 默认权限</h3>
        <guidePermission />
      </template>
      <template v-if="appProduct === 'bot' && roles.length">
        <h3>角色权限</h3>
        <label v-for="role in roles" :key="role.file" class="permissionRow">
          <span>{{ role.name }}</span>
          <select :value="permissionRule('bot', role.file)" :disabled="saving" @change="save('bot', role.file, $event)">
            <option value="inherit">跟随默认</option>
            <option v-for="mode in permissionModes" :key="mode" :value="mode">{{ permissionModeLabels[mode].label }}</option>
          </select>
        </label>
      </template>
      <section>
        <h3>Coda 工具限制</h3>
        <div class="permissionRow">
          <select v-model="tool" aria-label="选择工具">
            <option v-for="name in tools" :key="name" :value="name">{{ name }}</option>
          </select>
          <select :key="tool" :value="permissionRule('tool', tool)" :disabled="saving" aria-label="工具规则" @change="save('tool', tool, $event)">
            <option v-for="item in limits" :key="item.value" :value="item.value">{{ item.label }}</option>
          </select>
        </div>
        <div v-for="row in limited" :key="row.key" class="permissionRow">
          <span>{{ row.key }} · {{ row.value === "deny" ? "禁止" : "逐次确认" }}</span>
          <actionButton :disabled="saving" @click="update('tool', row.key, 'inherit')">恢复默认</actionButton>
        </div>
      </section>
      <h3>资源访问</h3>
      <button v-if="grants" type="button" class="permissionRow" @click="revealInOpenSettings('standingGrants')">
        <span>长期授权与待批</span>
        <span>{{ grants.grants.length }} 项授权 · {{ pending }} 项待批</span>
      </button>
      <details v-if="files">
        <summary>工作区文件 · {{ files.config?.readOnly ? "只读" : "可读写" }}</summary>
        <pluginConfigForm ref="fileForm" :plugin="files" :canManage="true" />
        <actionButton :disabled="!fileForm?.ready || fileForm.busy" @click="fileForm?.save()">保存文件权限</actionButton>
      </details>
      <button v-for="link in resources" :key="link.id" type="button" class="permissionRow" @click="revealInOpenSettings(link.id)">
        <span>{{ link.label }}<small v-if="link.id === 'kernels'">原生权限由内核管理，Coda 工具授权在对话中选择</small></span>
        <icon-chevron-right :size="16" />
      </button>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import axios from "axios";
import { IconChevronRight } from "@tabler/icons-vue";
import { builtinToolPlugins, botTools, hostTools, scienceTools, permissionModes, permissionModeLabels } from "@coda/bot";
import { appProduct } from "@/lib/appProduct";
import { hostCapabilities } from "@/lib/host";
import { revealInOpenSettings } from "@/lib/settingsReveal";
import { permissions, permissionRule, syncPermissions } from "@/stores/permissions";
import { bots, loadBots, errorMessage } from "@/components/bot/botState";
import { permissionAction, type ConnectorState } from "@/components/builtinTools/permissionConnector/grantTypes";
import grantPanel from "@/components/builtinTools/permissionConnector/configPanel.vue";
import guidePermission from "@/components/setupGuide/guidePermission.vue";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import pluginConfigForm from "./pluginMarket/pluginConfigForm.vue";
import type { Plugin } from "./pluginMarket/types";

const props = defineProps<{ visible: boolean; section?: "grants" | "history" }>();
const roles = computed(() => bots.value.filter(bot => !bot.members));
const saving = ref(false);
const tool = ref("bash");
const grants = ref<ConnectorState>();
const pending = computed(() => grants.value?.pending.filter(item => item.status === "pending").length ?? 0);
const files = ref<Plugin>();
const fileForm = ref<InstanceType<typeof pluginConfigForm>>();
const limits = [
  { value: "inherit", label: "跟随策略" },
  { value: "ask", label: "逐次确认" },
  { value: "deny", label: "禁止" },
];
const limited = computed(() => permissions.value.rules.filter(item => item.kind === "tool"));
const tools = computed(() => [...new Set([
  ...Object.values(builtinToolPlugins).flat(), ...Object.values(botTools), ...Object.values(hostTools), ...Object.values(scienceTools),
  "workspaceFiles", "memory", "runTeam", "subAgent", "workbench", "news", "harnessProject",
  ...limited.value.map(item => item.key),
])].sort());
const resources = [
  { id: "kernels", label: "外部内核", enabled: appProduct !== "work" },
  { id: "memory", label: "记忆", enabled: hostCapabilities.agent },
  { id: "pluginMarket", label: "插件与文件工具", enabled: hostCapabilities.pluginManage },
  { id: "mcp", label: "MCP 服务", enabled: hostCapabilities.mcp || hostCapabilities.pluginManage },
  { id: "deviceLink", label: "设备与接力", enabled: hostCapabilities.deviceLink },
].filter(item => item.enabled);

async function refresh() {
  try {
    await syncPermissions();
    if (props.section) return;
    if (appProduct === "bot") await loadBots();
    if (hostCapabilities.pluginManage) {
      const { data } = await axios.get("/api/tools/get", { headers: { "x-coda-workspace": "1" } });
      const installed: Plugin[] = data.data.tools;
      const fileTool = installed.find(item => item.name === "files" && item.builtin && item.enabled);
      files.value = fileTool && data.data.canManage ? { ...fileTool, type: "tool" } : undefined;
      if (appProduct === "bot" && installed.some(item => item.name === "permissionConnector" && item.builtin)) {
        grants.value = await permissionAction<ConnectorState>("state");
      }
    }
  } catch (error) {
    toast.error(errorMessage(error, "读取权限失败"));
  }
}

function save(kind: string, key: string, event: Event) {
  const target = event.target as HTMLSelectElement;
  const next = target.value;
  target.value = permissionRule(kind, key);
  void update(kind, key, next);
}

async function update(kind: string, key: string, value: string) {
  if (saving.value) return;
  saving.value = true;
  try {
    await syncPermissions({ kind, key, value });
  } catch (error) {
    toast.error(errorMessage(error, "更新权限失败"));
  } finally {
    saving.value = false;
  }
}

watch(() => props.visible, active => {
  if (active && props.section !== "grants") void refresh();
}, { immediate: true });
</script>

<style scoped lang="scss">
.permissionsPanel {
  display: grid;
  gap: var(--uiSpace8);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBody);

  h3 {
    font-size: inherit;
    margin: var(--uiSpace16) 0 var(--uiSpace4);
    &:first-child { margin-top: 0; }
  }

  summary { cursor: pointer; padding: var(--uiSpace8) 0; }
  .permissionRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace8) 0;
    text-align: left;
    min-width: 0;
    small { display: block; color: var(--uiTextSecondary); margin-top: var(--uiSpace4); }
    span { overflow-wrap: anywhere; }
    select {
      max-width: 55%;
      padding: var(--uiSpace6) var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusMd);
      color: inherit;
      background: var(--uiFillSubtle);
      font: inherit;
    }
  }

  button.permissionRow {
    font: inherit;
    background: transparent;
    color: inherit;
    border: 0;
    cursor: pointer;
    &:hover { color: var(--uiTextSecondary); }
  }
}
</style>
