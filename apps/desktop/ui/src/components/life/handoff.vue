<template>
  <section class="handoff">
    <strong>{{ item.title }}</strong>
    <p v-if="item.body && item.body !== item.title">{{ item.body }}</p>
    <a v-if="item.link" :href="item.link" target="_blank" rel="noopener noreferrer">{{ item.link }}</a>
    <div class="actions">
      <actionButton variant="secondary" @click="draft('bot')">继续到 Coda</actionButton>
      <actionButton v-if="harnessAvailable" variant="secondary" @click="draft('harness')">继续到 Harness</actionButton>
      <actionButton v-if="workbenchAvailable" variant="secondary" :disabled="busy" @click="load">转为 Work 待办</actionButton>
    </div>
    <template v-if="workspaces.length">
      <textInput v-model="todoTitle" maxlength="240" aria-label="待办标题" />
      <selectBox v-model="workspaceId" aria-label="协作空间" @change="loadSpaces">
        <selectOption v-for="space in workspaces" :key="space.workspaceId" :value="space.workspaceId" :label="space.name" />
      </selectBox>
      <selectBox v-model="spaceId" aria-label="待办分区">
        <selectOption v-for="section in spaces" :key="section.id" :value="section.id" :label="section.name" />
      </selectBox>
      <actionButton variant="ink" :loading="busy" :disabled="!spaceId" @click="createTodo">将标题和正文写入所选空间</actionButton>
    </template>
    <actionButton :disabled="busy" @click="emit('back')">返回</actionButton>
  </section>
</template>

<script setup lang="ts">
import axios from "axios";
import { ref } from "vue";
import actionButton from "@coda/ui/actionButton";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import textInput from "@coda/ui/textInput";
import { activeBotFile, bots } from "@/components/bot/botState";
import type { LifeEntry, WorkspaceTodoChange } from "@coda/contracts/clientPolicy";
import { clientApi } from "@coda/contracts/clientApi";
import { harnessAvailable, workbenchAvailable } from "@/lib/appMode";
import { askCoda, sendToHarness } from "@/lib/news";
import { toast } from "@/components/ui/toast";
import { lifeOpen } from "./records";

const props = defineProps<{ item: LifeEntry }>();
const emit = defineEmits<{ back: [] }>();
const busy = ref(false);
const workspaceId = ref("");
const spaceId = ref("");
const todoTitle = ref(props.item.title.slice(0, 240).replace(/[\uD800-\uDBFF]$/, ""));
const workspaces = ref<{ workspaceId: string; name: string }[]>([]);
const spaces = ref<{ id: string; name: string }[]>([]);
const headers = { "x-coda-workspace": "1", "x-coda-desktop": "1" };
function body() {
  return [props.item.body, props.item.link].filter(Boolean).join("\n");
}
async function draft(target: "bot" | "harness") {
  const bot = bots.value.find(row => row.file === activeBotFile.value && !row.members)
    ?? bots.value.find(row => row.isDefault && !row.members) ?? bots.value.find(row => !row.members);
  if (target === "bot" && !bot) { toast.info("请先打开 Coda 单聊"); return; }
  const prompt = [props.item.title, body()].filter(Boolean).join("\n");
  lifeOpen.value = false;
  if (target === "bot") await askCoda({ prompt, botFile: bot?.file });
  else await sendToHarness({ prompt });
}
async function load() {
  busy.value = true;
  try {
    const { data } = await axios.get(clientApi.workspaceList.path, { headers });
    workspaces.value = data.data.workspaces;
    if (!workspaces.value.length) { toast.info("请先在 Work 打开协作空间"); return; }
    workspaceId.value = workspaces.value[0].workspaceId;
    await loadSpaces();
  } catch { toast.error("无法读取协作空间"); }
  finally { busy.value = false; }
}
async function loadSpaces() {
  const id = workspaceId.value;
  spaces.value = [];
  spaceId.value = "";
  try {
    const { data } = await axios.post(clientApi.workspaceOverview.path, { workspaceId: id }, { headers });
    if (id !== workspaceId.value) return;
    spaces.value = data.data.spaces;
    spaceId.value = spaces.value[0]?.id ?? "";
    if (!spaceId.value) toast.info("请先在 Work 创建分区");
  } catch { toast.error("无法读取分区"); }
}
async function createTodo() {
  if (busy.value || !spaceId.value || !todoTitle.value.trim()) return;
  busy.value = true;
  const bodyMd = todoTitle.value === props.item.title ? body() : props.item.title + "\n" + body();
  const input: WorkspaceTodoChange = { workspaceId: workspaceId.value, spaceId: spaceId.value, title: todoTitle.value, bodyMd };
  try {
    const { data } = await axios.post(clientApi.workspaceTodosUpsert.path, input, { headers });
    if (data.code !== 200) throw new Error(data.message);
    toast.success("已写入 Work 待办");
    emit("back");
  } catch (error) { toast.error(error instanceof Error ? error.message : "创建待办失败"); }
  finally { busy.value = false; }
}
</script>

<style scoped lang="scss">
.handoff {
  display: grid;
  gap: var(--uiSpace12);
  overflow-wrap: anywhere;
  p { white-space: pre-wrap; }
  a { color: var(--uiBrand); }
  .actions { display: flex; gap: var(--uiSpace8); flex-wrap: wrap; }
}
</style>
