<template>
  <section class="preferencePanel" :inert="busy || !!cleanup">
    <div class="row">
      <label>生活领域
        <selectBox v-model="domain" :disabled="!!draft" ariaLabel="生活领域" @change="load(0)">
          <selectOption v-for="(label, key) in domains" :key="key" :value="key" :label="label" />
        </selectBox>
      </label>
      <label v-if="result?.learningEnabled != null" class="learning">
        <toggleSwitch :modelValue="result.learningEnabled" :disabled="!!draft"
          @change="save({ action: 'setLearning', domain, enabled: $event })" />
        自动学习
      </label>
      <actionButton v-if="!draft" variant="secondary" size="medium" @click="edit()">新建固定规则</actionButton>
      <actionButton v-if="!draft" @click="load(0)">刷新</actionButton>
      <actionButton v-if="!draft" @click="previewClear()">清空生活偏好</actionButton>
    </div>
    <form v-if="draft" @submit.prevent="store">
      <label>{{ objectName }}<textInput v-model="draft.subject" autofocus maxlength="100" required /></label>
      <label>{{ financial ? "用途" : "场景" }}<textInput v-model="draft.scene" maxlength="100" required /></label>
      <template v-if="financial">
        <label>方向
          <selectBox v-model="draft.direction" ariaLabel="规则方向" @change="categoryId = ''">
            <selectOption value="expense" label="支出" />
            <selectOption value="income" label="收入" />
          </selectBox>
        </label>
        <categoryPicker v-model="categoryId" :direction="draft.direction || 'expense'" :categories="categories" />
      </template>
      <label v-else>偏好值<textInput v-model="draft.value" maxlength="100" required /></label>
      <div class="row">
        <actionButton size="medium" @click="draft = undefined">取消</actionButton>
        <actionButton size="medium" nativeType="submit" variant="ink" :disabled="financial && !validCategory">
          {{ draft.fixed ? "保存固定规则" : "确认并固定" }}
        </actionButton>
      </div>
    </form>
    <template v-else>
      <div v-for="row in result?.preferences" :key="row.id" class="row">
        <div class="description">
          <strong>{{ row.subject }} · {{ row.scene }}</strong>
          <span>{{ describe(row) }}</span>
        </div>
        <actionButton variant="secondary" @click="edit(row)">{{ row.fixed ? "修改" : "修改并固定" }}</actionButton>
        <actionButton @click="previewClear(row)">遗忘</actionButton>
      </div>
      <div v-if="offset || (result && result.total > limit)" class="row">
        <actionButton :disabled="!offset" @click="load(offset - limit)">上一页</actionButton>
        <span>第 {{ offset / limit + 1 }} 页</span>
        <actionButton :disabled="!result || offset + limit >= result.total" @click="load(offset + limit)">下一页</actionButton>
      </div>
    </template>
  </section>
  <modalDialog :modelValue="!!cleanup" :title="cleanup?.reviewed ? '确认清理本机偏好' : '核对清理范围'"
    @update:modelValue="cleanup = undefined" @opened="focusCancel">
    <div v-if="cleanup" class="clearPreview" aria-live="polite">
      <strong>本机 · {{ domains[cleanup.domain] }} · {{ cleanup.preference ? '单条偏好' : '整个领域' }}</strong>
      <template v-if="cleanup.preference">
        <span>{{ cleanup.preference.subject }} · {{ cleanup.preference.scene }}</span>
        <span>{{ describe(cleanup.preference) }}</span>
      </template>
      <span>学习偏好 {{ cleanup.counts.learned }} 条，学习反馈 {{ cleanup.counts.feedback }} 条</span>
      <span>历史反馈 {{ cleanup.counts.undoFeedback }} 条，移除分类建议 {{ cleanup.counts.suggestions }} 项</span>
      <checkBox v-if="!cleanup.reviewed && !cleanup.preference && cleanup.counts.fixed"
        :modelValue="cleanup.includeFixed" :disabled="busy" @change="previewClear(undefined, $event)">
        同时清除 {{ cleanup.counts.fixed }} 条固定规则
      </checkBox>
      <span v-else>{{ cleanup.includeFixed ? "清除" : "保留" }}固定规则 {{ cleanup.counts.fixed }} 条</span>
      <span>保留账本、分类及用途关联、标签、原件和自动学习设置。</span>
      <span>如已开启「生活记忆」的 iCloud 同步，清理会关闭本机整项同步。iCloud 保留已有规则，重新开启后可能同步回来。</span>
      <strong v-if="cleanup.reviewed">清理后无法撤销，撤销旧账也无法恢复这些偏好。</strong>
    </div>
    <template #footer>
      <div v-if="cleanup" class="dialogActions">
        <actionButton ref="cancelButton" variant="secondary" size="medium" @click="cleanup = undefined">取消</actionButton>
        <actionButton v-if="!cleanup.reviewed" variant="ink" size="medium" :disabled="busy || !cleanup.total"
          @click="reviewClear">继续</actionButton>
        <actionButton v-else variant="danger" size="medium" :disabled="busy" @click="applyClear">
          <icon-trash :size="16" aria-hidden="true" />{{ cleanup.preference ? "确认遗忘" : "清空本机偏好" }}
        </actionButton>
      </div>
    </template>
  </modalDialog>
</template>

<script lang="ts" setup>
import { computed, ref } from "vue";
import { IconTrash } from "@tabler/icons-vue";
import type { LifeCategory, LifeCommand, LifePreference, LifePreferencePreview, LifeResult } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import checkBox from "@coda/ui/checkBox";
import modalDialog from "@coda/ui/modalDialog";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import textInput from "@coda/ui/textInput";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { toast } from "@/components/ui/toast";
import categoryPicker from "./categoryPicker.vue";
import { categoryLabel, createLifeWriter, kinds, lifeError, lifeRequest, momentLabel } from "./records";

const props = defineProps<{ categories: LifeCategory[] }>();
const emit = defineEmits<{ forgotten: [] }>();
const busy = defineModel<boolean>("busy", { required: true });
const domains: Record<string, string> = { ledger: "记账", transfer: "转账", reminder: "提醒", shopping: "购物", belonging: "物品" };
const domain = ref("ledger");
const financial = computed(() => domain.value === "ledger" || domain.value === "transfer");
const objectName = computed(() => domain.value === "transfer" ? "交易对方" : domain.value === "ledger" ? "商户" : "对象");
const draft = ref<LifePreference>();
const categoryId = ref("");
const validCategory = computed(() => props.categories.some(row =>
  row.id === categoryId.value && row.kind === draft.value?.direction && !row.hidden));
const write = createLifeWriter();
const offset = ref(0);
const limit = 20;
const result = ref<LifeResult>();
const cancelButton = ref<InstanceType<typeof actionButton>>();
const cleanup = ref<{
  domain: string;
  preference?: LifePreference;
  includeFixed: boolean;
  counts: LifePreferencePreview;
  total: number;
  reviewed: boolean;
}>();
defineExpose({ editing: computed(() => !!draft.value) });

function describe(row: LifePreference) {
  return [row.direction && kinds[row.direction], categoryLabel(props.categories, row.categoryId) || row.value || row.categoryId,
    row.fixed ? "已固定" : "学习 " + row.count + " 次", row.lastUsed && momentLabel(row.lastUsed)].filter(Boolean).join(" · ");
}

function edit(row?: LifePreference) {
  categoryId.value = row?.categoryId ?? "";
  draft.value = row ? { ...row } : {
    domain: domain.value, subject: "", scene: "", direction: financial.value ? "expense" : undefined, fixed: true,
  };
}

async function load(start: number) {
  busy.value = true;
  result.value = undefined;
  offset.value = start;
  try {
    result.value = await lifeRequest({ action: "preferences", domain: domain.value, offset: start, limit });
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}

async function save(command: LifeCommand) {
  if (busy.value) return;
  busy.value = true;
  try {
    await write(command);
    if (command.action === "forgetPreference" || command.action === "clearPreferences") emit("forgotten");
    draft.value = undefined;
    toast.success("生活偏好已更新");
    await load(0);
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}

function store() {
  const row = draft.value;
  if (!row || (financial.value && !validCategory.value)) return;
  void save({
    action: "savePreference",
    preference: {
      id: row.id, domain: row.domain, subject: row.subject.trim(), scene: row.scene.trim(), fixed: true,
      direction: row.direction, categoryId: financial.value ? categoryId.value : undefined, value: row.value?.trim(),
    },
  });
}

function focusCancel() {
  cancelButton.value?.$el.focus();
}

async function previewClear(preference?: LifePreference, includeFixed = !!preference?.fixed) {
  if (busy.value) return;
  const selected = domain.value;
  const previous = cleanup.value;
  busy.value = true;
  try {
    const response = await lifeRequest({ action: "previewClearPreferences", domain: selected, enabled: includeFixed, preference });
    if (previous !== cleanup.value || selected !== domain.value) return;
    const counts = response.preferencePreview;
    if (!counts?.token) throw new Error("请重新预览清理范围");
    cleanup.value = { domain: selected, preference, includeFixed, counts, total: response.total, reviewed: false };
  } catch (error) {
    cleanup.value = undefined;
    lifeError(error);
  } finally { busy.value = false; }
}

function reviewClear() {
  if (busy.value || !cleanup.value?.total) return;
  cleanup.value.reviewed = true;
  focusCancel();
}

function applyClear() {
  const scope = cleanup.value;
  if (busy.value || !scope?.reviewed || !scope.total || scope.domain !== domain.value) return;
  cleanup.value = undefined;
  void save({
    action: scope.preference ? "forgetPreference" : "clearPreferences", domain: scope.domain,
    preference: scope.preference, enabled: scope.includeFixed, text: scope.counts.token, confirmed: true,
  });
}

void load(0);
</script>

<style scoped lang="scss">
.clearPreview {
  display: grid;
  gap: var(--uiSpace12);
  overflow-wrap: anywhere;
  font-variant-numeric: tabular-nums;
}

.preferencePanel {
  display: grid;
  gap: var(--uiSpace12);
  min-width: 0;

  .row, .learning {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .row {
    .description {
      display: grid;
      flex: 1 1 220px;
      gap: var(--uiSpace4);
      overflow-wrap: anywhere;
      span { color: var(--uiTextSecondary); }
    }
    > label:first-child { flex: 1 1 160px; }
  }

  form {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 230px), 1fr));
    align-items: end;
    gap: var(--uiSpace16);
    .row { grid-column: 1 / -1; justify-content: end; }
  }

  label:not(.learning) {
    display: grid;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
  }
}
</style>
