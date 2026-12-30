<template>
  <section class="categoryPanel" :inert="busy">
    <div v-if="!editing && !backfill" class="row">
      <actionButton @click="emit('back')">返回生活</actionButton>
      <segmentedRadio v-model="tab" :options="tabs" aria-label="分类与记忆" />
    </div>
    <preferencePanel v-if="tab === 'preferences'" ref="preferences" v-model:busy="busy" :categories="categories" @forgotten="refresh" />
    <form v-else-if="change" @submit.prevent="saveCategory">
      <label>所属一级分类
        <selectBox v-model="change.parentId" :disabled="!!change.id || !!change.purpose" ariaLabel="所属一级分类">
          <selectOption v-for="row in roots" :key="row.id" :value="row.id" :label="rootLabel(row.id)" />
        </selectBox>
      </label>
      <label>二级分类名称<textInput v-model="change.name" autofocus maxlength="100" required /></label>
      <label>排序（小值优先）<numberInput v-model="change.sort" :precision="0" /></label>
      <checkBox v-if="change.id" v-model="change.hidden">隐藏此分类</checkBox>
      <span v-if="change.purpose" class="wide">关联用途 · {{ change.purpose }}</span>
      <div class="wide row">
        <actionButton size="medium" @click="change = undefined">取消</actionButton>
        <actionButton size="medium" nativeType="submit" variant="ink" :disabled="!change.name.trim()">
          {{ change.id ? "保存分类" : "创建二级分类" }}
        </actionButton>
      </div>
    </form>
    <template v-else-if="backfill">
      <strong>回填至 {{ rootLabel(backfill.parentId) }} / {{ backfill.name }}</strong>
      <form @submit.prevent="previewHistory">
        <label>匹配用途<textInput v-model="backfill.purpose" maxlength="100" required /></label>
        <label>开始日期（含当日）<input type="date" v-model="start" /></label>
        <label>结束日期（含当日）<input type="date" v-model="end" /></label>
        <div class="wide row">
          <actionButton size="medium" @click="backfill = undefined">返回分类</actionButton>
          <actionButton size="medium" nativeType="submit" variant="secondary">预览历史账单</actionButton>
        </div>
      </form>
      <div v-if="preview" class="card" role="status">
        <span>本批 {{ preview.count }} 笔 · 合计 {{ money(preview.cents) }}</span>
        <template v-if="preview.count">
          <span>{{ momentLabel(preview.start) }} 至 {{ momentLabel(preview.end) }}</span>
          <span v-if="preview.count === 1000">每批最多 1000 笔，处理后可再次预览。</span>
          <div class="row">
            <actionButton size="medium" variant="ink" @click="applyHistory">确认回填本批</actionButton>
          </div>
        </template>
      </div>
    </template>
    <template v-else-if="tab === 'suggestions'">
      <actionButton v-if="deferred.length" @click="deferred = []">查看稍后处理的建议</actionButton>
      <div v-for="row in visibleSuggestions" :key="suggestionKey(row)" class="card">
        <strong>{{ rootLabel(row.parentId) }} / {{ row.name }}</strong>
        <span>{{ momentLabel(row.start) }} 至 {{ momentLabel(row.end) }} · {{ row.count }} 笔 · {{ money(row.cents) }}</span>
        <div class="row">
          <actionButton variant="ink" @click="create(row)">创建</actionButton>
          <actionButton v-if="mergeTargets(row).length" variant="secondary" @click="merging = row; target = ''">并入已有类</actionButton>
          <actionButton @click="deferred.push(suggestionKey(row))">稍后处理</actionButton>
          <actionButton @click="ignore(row)">忽略</actionButton>
        </div>
        <div v-if="merging === row" class="row">
          <label>目标二级分类
            <selectBox v-model="target" ariaLabel="目标二级分类">
              <selectOption v-for="child in mergeTargets(row)" :key="child.id" :value="child.id" :label="child.name" />
            </selectBox>
          </label>
          <actionButton :disabled="!target" variant="ink" @click="merge(row)">确认并入</actionButton>
        </div>
      </div>
    </template>
    <template v-else>
      <div class="row">
        <label>一级分类
          <selectBox v-model="parentId" ariaLabel="筛选一级分类">
            <selectOption value="" label="全部分类" />
            <selectOption v-for="row in roots" :key="row.id" :value="row.id" :label="rootLabel(row.id)" />
          </selectBox>
        </label>
        <actionButton size="medium" variant="ink" :disabled="!roots.length" @click="create()">新建二级分类</actionButton>
        <actionButton @click="refresh">刷新</actionButton>
      </div>
      <div v-for="row in children" :key="row.id" class="row">
        <span class="description">{{ rootLabel(row.parentId) }} / {{ row.name }}{{ row.hidden ? "（已隐藏）" : "" }}</span>
        <actionButton variant="secondary" @click="edit(row)">修改</actionButton>
        <actionButton v-if="!row.hidden" @click="history(row)">回填历史</actionButton>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type {
  LifeCategory, LifeCategoryChange, LifeCategoryPreview, LifeCategorySuggestion, LifeCommand,
} from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import checkBox from "@coda/ui/checkBox";
import numberInput from "@coda/ui/numberInput";
import segmentedRadio from "@coda/ui/segmentedRadio";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import textInput from "@coda/ui/textInput";
import { toast } from "@/components/ui/toast";
import { confirmLife, createLifeWriter, kinds, lifeError, lifeRequest, momentLabel, money } from "./records";
import preferencePanel from "./preferencePanel.vue";

const props = defineProps<{
  categories: LifeCategory[];
  suggestions: LifeCategorySuggestion[];
  refresh: () => Promise<void>;
}>();
const emit = defineEmits<{ back: []; changed: [] }>();
const busy = defineModel<boolean>("busy", { required: true });
const tab = ref(props.suggestions.length ? "suggestions" : "categories");
const tabs = computed(() => [
  { label: "二级分类", value: "categories" },
  { label: "建议 " + props.suggestions.length, value: "suggestions" },
  { label: "生活偏好", value: "preferences" },
]);
const parentId = ref("");
const roots = computed(() => props.categories.filter(row => !row.parentId));
const children = computed(() => props.categories.filter(row => row.parentId && (!parentId.value || row.parentId === parentId.value)));
const change = ref<LifeCategoryChange>();
const preferences = ref<InstanceType<typeof preferencePanel>>();
const editing = computed(() => !!change.value || !!preferences.value?.editing);
defineExpose({ editing });
const deferred = defineModel<string[]>("deferred", { required: true });
const merging = ref<LifeCategorySuggestion>();
const target = ref("");
const suggestionKey = (row: LifeCategorySuggestion) => row.parentId + "/" + row.name;
const visibleSuggestions = computed(() => props.suggestions.filter(row => !deferred.value.includes(suggestionKey(row))));
const mergeTargets = (row: LifeCategorySuggestion) => props.categories.filter(child => child.parentId === row.parentId && !child.hidden);
const write = createLifeWriter();

function rootLabel(id?: string) {
  const root = roots.value.find(row => row.id === id);
  return root ? kinds[root.kind] + " · " + root.name : id;
}
function create(row?: LifeCategorySuggestion) {
  change.value = {
    parentId: row?.parentId || parentId.value || roots.value[0].id, name: row?.name ?? "", purpose: row?.name, sort: 0,
  };
}
function edit(row: LifeCategory) {
  if (row.parentId) change.value = {
    id: row.id, parentId: row.parentId, name: row.name, hidden: !!row.hidden, sort: row.sort ?? 0,
  };
}
async function update(command: LifeCommand) {
  if (busy.value) return;
  busy.value = true;
  try {
    const result = await write(command);
    change.value = undefined;
    merging.value = undefined;
    const saved = result.categories?.[0];
    if (saved && command.categoryChange?.purpose) history(saved, command.categoryChange.purpose);
    if (command.action === "backfillCategory") {
      backfill.value = undefined;
      toast.success("本批已回填，可在生活记录中撤销");
    } else toast.success("分类已更新");
    emit("changed");
    await props.refresh();
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}
function saveCategory() {
  if (change.value?.name.trim()) void update({ action: "saveCategory", categoryChange: { ...change.value, name: change.value.name.trim() } });
}
function merge(row: LifeCategorySuggestion) {
  const child = mergeTargets(row).find(child => child.id === target.value);
  if (child) void update({ action: "mergeCategory", categoryChange: {
    parentId: row.parentId, id: child.id, name: child.name, purpose: row.name,
  } });
}
async function ignore(row: LifeCategorySuggestion) {
  if (await confirmLife("忽略「" + rootLabel(row.parentId) + " / " + row.name + "」的分类建议？", "忽略")) {
    await update({ action: "ignoreCategory", categoryChange: { parentId: row.parentId, name: row.name } });
  }
}

const backfill = ref<LifeCategoryChange>();
const start = ref("");
const end = ref("");
const preview = ref<LifeCategoryPreview>();
watch([backfill, start, end], () => { preview.value = undefined; }, { deep: true });
function history(row: LifeCategory, purpose = row.name) {
  if (!row.parentId) return;
  backfill.value = { id: row.id, parentId: row.parentId, name: row.name, purpose };
  start.value = end.value = "";
}
function historyRange() {
  const until = end.value ? new Date(end.value + "T00:00:00") : undefined;
  if (until) until.setDate(until.getDate() + 1);
  return {
    categoryChange: backfill.value, start: start.value ? new Date(start.value + "T00:00:00").getTime() : undefined,
    end: until?.getTime(),
  };
}
async function previewHistory() {
  if (busy.value) return;
  busy.value = true;
  preview.value = undefined;
  try {
    const result = await lifeRequest({ action: "previewCategory", ...historyRange() });
    preview.value = result.categoryPreview;
  } catch (error) { lifeError(error); }
  finally { busy.value = false; }
}
function applyHistory() {
  if (!preview.value?.count) return;
  void update({ action: "backfillCategory", ...historyRange(), text: preview.value.token });
}
</script>

<style scoped lang="scss">
.categoryPanel {
  display: grid;
  gap: var(--uiSpace12);
  overflow-wrap: anywhere;
  font-variant-numeric: tabular-nums;

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    align-items: center;
    .description { flex: 1 1 220px; }
    label { flex: 1 1 170px; }
    .segmentedRadio { max-width: 100%; overflow: auto; }
  }
  form {
    display: grid;
    align-items: end;
    gap: var(--uiSpace16);
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 210px), 1fr));
    .wide { grid-column: 1 / -1; }
    .row { justify-content: end; }
  }
  label:not(.checkBox) {
    display: grid;
    gap: var(--uiSpace6);
    min-width: 0;
    color: var(--uiTextSecondary);
    input {
      min-width: 0;
      padding: var(--uiSpace8);
      background: var(--uiFillDefault);
      border: 0;
      border-radius: var(--uiRadiusControl);
      font: inherit;
      color: var(--uiTextPrimary);
      &:focus-visible { background: var(--uiInputFocusBg); }
    }
  }
  .card {
    display: grid;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    background: var(--uiFillSubtle);
    border-radius: var(--uiRadiusCard);
  }
}
</style>
