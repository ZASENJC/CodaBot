<template>
  <modalDialog :modelValue="state.visible" class="workDialog" width="480px" alignCenter :beforeClose="beforeClose" @update:modelValue="close">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="warning"><icon-alert-triangle aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ dialogTitle }}</span>
    </template>

    <div class="removeDialogBody">
      <p class="warningLead">{{ warningLead }}{{ deletionNotice }}</p>

      <div v-if="state.loading" class="previewLoading" role="status">正在检查可保留的核心记忆…</div>

      <div v-else-if="state.previewError" class="previewErrorBox">
        <inlineAlert :title="state.previewError" type="error" showIcon />
        <actionButton variant="secondary" size="small" compactTouch @click="retryPreview">重试检查</actionButton>
      </div>

      <div v-else-if="state.memories.length || state.skills.length" class="retainBox">
        <div v-if="state.memories.length" class="retainGroup">
          <div class="groupHeader">
            <checkBox :modelValue="allMemoriesChecked" @change="toggleAllMemories">
              <span class="groupTitle">保留核心高熵记忆并入全局共享（{{ selectedMemoryIds.size }} / {{ state.memories.length }}）</span>
            </checkBox>
          </div>
          <div class="retainList">
            <checkBox
              v-for="mem in state.memories"
              :key="mem.id"
              class="retainItem"
              :modelValue="selectedMemoryIds.has(mem.id)"
              @change="val => setMemoryChecked(mem.id, val)">
              <span class="retainContent">
                <span v-if="state.targets.length > 1 && mem.botName" class="retainBotTag">「{{ mem.botName }}」</span>
                <span>{{ mem.content }}</span>
              </span>
            </checkBox>
          </div>
        </div>

        <div v-if="state.skills.length" class="retainGroup">
          <div class="groupHeader">
            <checkBox :modelValue="allSkillsChecked" @change="toggleAllSkills">
              <span class="groupTitle">保留会话沉淀技能至全局技能库（{{ selectedSkillKeys.size }} / {{ state.skills.length }}）</span>
            </checkBox>
          </div>
          <div class="retainList">
            <checkBox
              v-for="skill in state.skills"
              :key="skill.key"
              class="retainItem"
              :modelValue="selectedSkillKeys.has(skill.key)"
              @change="val => setSkillChecked(skill.key, val)">
              <span class="retainContent">
                <strong>{{ skill.name }}</strong>
                <span v-if="skill.description" class="retainSub"> · {{ skill.description }}</span>
              </span>
            </checkBox>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="state.removing" @click="close">取消</actionButton>
      <actionButton variant="danger" size="medium" compactTouch :disabled="state.loading || !state.previewReady" :loading="state.removing" @click="confirm">删除</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import { IconAlertTriangle } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import checkBox from "@/components/ui/checkBox.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import { toast } from "@/components/ui/toast";
import { clientApi } from "@coda/contracts/clientApi";
import type { ClientBotRevision } from "@coda/contracts/clientPolicy";
import { botRequest, deletionNotice, errorMessage, findBot, isUnreachable, loadBots, selectedCards, type BotSummary } from "./botState";

// 删除一张或多张卡牌，桌面与手机共用：先列出可保留的记忆与技能，确认后逐个删除并刷新列表。

type RetainableMemory = {
  id: string;
  botFile: string;
  botName: string;
  content: string;
  why?: string | null;
};
type RetainableSkill = {
  key: string;
  botFile: string;
  botName: string;
  slug: string;
  name: string;
  description: string;
};

const previewChunkSize = 100;

const state = reactive<{
  visible: boolean;
  loading: boolean;
  removing: boolean;
  previewReady: boolean;
  previewError: string;
  targets: BotSummary[];
  memories: RetainableMemory[];
  skills: RetainableSkill[];
}>({
  visible: false,
  loading: false,
  removing: false,
  previewReady: false,
  previewError: "",
  targets: [],
  memories: [],
  skills: [],
});

let requested: string[] = [];
let confirmedRevisions: Record<string, string> = {};
const selectedMemoryIds = ref<Set<string>>(new Set());
const selectedSkillKeys = ref<Set<string>>(new Set());
let openSeq = 0;

const dialogTitle = computed(() => {
  if (state.targets.length > 1) return `删除 ${state.targets.length} 项`;
  const single = state.targets[0];
  return single?.members ? "删除群聊" : "删除 Coda";
});

const warningLead = computed(() => {
  if (state.targets.length > 1) {
    const names = state.targets.slice(0, 3).map(bot => `「${bot.name}」`).join("");
    return `删除后${names}${state.targets.length > 3 ? "等" : "这"} ${state.targets.length} 项的对话记录、例行任务与未勾选的私有记忆都会删除，无法恢复。`;
  }
  const single = state.targets[0];
  if (!single) return "";
  return `删除后「${single.name}」的对话记录、例行任务与未勾选的私有记忆都会删除，无法恢复。`;
});

const allMemoriesChecked = computed(
  () => state.memories.length > 0 && selectedMemoryIds.value.size === state.memories.length,
);
const allSkillsChecked = computed(
  () => state.skills.length > 0 && selectedSkillKeys.value.size === state.skills.length,
);

function setMemoryChecked(id: string, checked: boolean) {
  const next = new Set(selectedMemoryIds.value);
  if (checked) next.add(id);
  else next.delete(id);
  selectedMemoryIds.value = next;
}

function toggleAllMemories(checked: boolean) {
  selectedMemoryIds.value = checked ? new Set(state.memories.map(m => m.id)) : new Set();
}

function setSkillChecked(key: string, checked: boolean) {
  const next = new Set(selectedSkillKeys.value);
  if (checked) next.add(key);
  else next.delete(key);
  selectedSkillKeys.value = next;
}

function toggleAllSkills(checked: boolean) {
  selectedSkillKeys.value = checked ? new Set(state.skills.map(s => s.key)) : new Set();
}

// 删除进行中不能关闭（右上角、点遮罩或 Esc）。
function beforeClose(done: () => void) {
  if (!state.removing) done();
}

function close() {
  openSeq += 1;
  state.loading = false;
  state.visible = false;
}

// 逐个删除：正在回复或核对后又有新内容的会被服务端拒绝，其余照常删除，最后一起提示。连接中断时不再试剩下的，免得逐个等到超时。
async function confirm() {
  if (state.loading || state.removing || !state.previewReady) return;
  state.removing = true;
  const removed = new Set<string>();
  let failure: unknown;
  for (const { file } of state.targets) {
    try {
      await botRequest("delete", clientApi.botRemove.path, {
        file,
        expectedRevision: confirmedRevisions[file],
        retainMemoryIds: state.memories.filter(mem => mem.botFile === file && selectedMemoryIds.value.has(mem.id)).map(mem => mem.id),
        retainSkills: state.skills.filter(skill => skill.botFile === file && selectedSkillKeys.value.has(skill.key)).map(skill => skill.slug),
      });
      removed.add(file);
    } catch (error) {
      failure = error;
      if (isUnreachable(error)) break;
    }
  }
  await loadBots().catch(() => {});
  state.removing = false;
  close();
  // 请求超时但其实已删掉的，刷新后不在列表里，不算失败。没删掉的仍保持选中，不在这次删除里的选中不变。
  const left = state.targets.map(bot => bot.file).filter(file => !removed.has(file) && findBot(file));
  selectedCards.value = selectedCards.value.filter(file => !requested.includes(file) || left.includes(file));
  if (left.length) toast.error(`${state.targets.length > 1 ? `${left.length} 项未删除：` : ""}${errorMessage(failure, "删除失败，请重试")}`);
}

async function loadPreview(seq: number, files: string[]) {
  if (!files.length) {
    if (seq !== openSeq) return;
    state.loading = false;
    state.previewError = "";
    state.previewReady = true;
    return;
  }
  state.loading = true;
  state.previewError = "";
  state.previewReady = false;
  try {
    const revisions: Record<string, string> = {};
    const memById = new Map<string, RetainableMemory>();
    const skillByKey = new Map<string, RetainableSkill>();
    for (let offset = 0; offset < files.length; offset += previewChunkSize) {
      if (seq !== openSeq) return;
      const chunk = files.slice(offset, offset + previewChunkSize);
      const preview = await botRequest<{
        revisions: ClientBotRevision[];
        memories: RetainableMemory[];
        skills: RetainableSkill[];
      }>("get", clientApi.botRemovePreview.path, { files: chunk.join(",") });
      if (seq !== openSeq) return;
      for (const file of chunk) {
        const revision = preview.revisions?.find(row => row.file === file)?.revision;
        if (!revision) throw new Error("无法确认会话版本，请更新执行端后重试");
        revisions[file] = revision;
      }
      for (const mem of preview.memories ?? []) {
        if (!memById.has(mem.id)) memById.set(mem.id, mem);
      }
      for (const skill of preview.skills ?? []) {
        if (!skillByKey.has(skill.key)) skillByKey.set(skill.key, skill);
      }
    }
    if (seq !== openSeq) return;
    confirmedRevisions = revisions;
    state.memories = Array.from(memById.values());
    state.skills = Array.from(skillByKey.values());
    selectedMemoryIds.value = new Set(state.memories.map(m => m.id));
    selectedSkillKeys.value = new Set(state.skills.map(s => s.key));
    state.previewReady = true;
  } catch (err) {
    if (seq !== openSeq) return;
    state.memories = [];
    state.skills = [];
    selectedMemoryIds.value = new Set();
    selectedSkillKeys.value = new Set();
    state.previewReady = false;
    state.previewError = errorMessage(err, "检查可保留记忆失败，请重试后再删除");
  } finally {
    if (seq === openSeq) state.loading = false;
  }
}

function retryPreview() {
  if (!state.visible || state.loading) return;
  void loadPreview(openSeq, state.targets.map(bot => bot.file));
}

// 默认 Coda 无法删除（服务端也会拒绝），选中里有它时跳过。
function open(files: string[]) {
  const targets = files.flatMap(file => findBot(file) ?? []).filter(bot => !bot.isDefault);
  if (!targets.length || state.removing) return;
  requested = files;
  state.targets = targets;
  state.memories = [];
  state.skills = [];
  selectedMemoryIds.value = new Set();
  selectedSkillKeys.value = new Set();
  state.visible = true;
  void loadPreview(++openSeq, targets.map(bot => bot.file));
}

defineExpose({ open });
</script>

<style scoped lang="scss">
.removeDialogBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .warningLead {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .previewLoading {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }

  .previewErrorBox {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--uiSpace8);
  }

  .retainBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    padding: var(--uiSpace10) var(--uiSpace12);
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .retainGroup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);

      & + .retainGroup {
        padding-top: var(--uiSpace8);
        border-top: 1px solid var(--uiBorderSubtle);
      }

      .groupHeader {
        .groupTitle {
          font-weight: 600;
          color: var(--uiTextPrimary);
        }
      }

      .retainList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        max-height: 180px;
        padding-left: var(--uiSpace8);
        overflow-y: auto;

        .retainItem {
          align-items: flex-start;

          .retainContent {
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            line-height: 1.45;
            word-break: break-word;

            .retainBotTag {
              color: var(--uiTextPrimary);
              font-weight: 500;
            }

            .retainSub {
              color: var(--uiTextTertiary);
            }
          }
        }
      }
    }
  }
}
</style>
