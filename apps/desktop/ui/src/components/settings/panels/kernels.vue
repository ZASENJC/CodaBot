<template>
  <div class="kernelsPanel" :aria-busy="loading">
    <div class="settingSubTitle kernelsHead">
      <span>本机内核</span>
      <actionButton size="small" compactTouch :loading="checking" :disabled="loading || Boolean(registryBusy)" @click="checkUpdates">检查更新</actionButton>
    </div>
    <inlineAlert v-if="error" :title="error" type="error" showIcon />

    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">自动检查内核更新</span>
        <span class="settingRowDesc">启动时和每六小时检查已安装的内核，更新前由你确认</span>
      </div>
      <toggleSwitch :modelValue="kernelUpdatePrefs.automatic" aria-label="自动检查内核更新"
        @change="value => setUpdatePrefs({ automatic: value })" />
    </div>
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">发现新版本时提醒</span>
        <span class="settingRowDesc">每个版本只提醒一次，关闭后仍可在这里查看</span>
      </div>
      <toggleSwitch :modelValue="kernelUpdatePrefs.reminders" :disabled="!kernelUpdatePrefs.automatic"
        aria-label="发现新版本时提醒" @change="value => setUpdatePrefs({ reminders: value })" />
    </div>

    <!-- Harness 顶栏的切换条；Science 单独的 App 没有 -->
    <template v-if="hasHarness">
      <div class="settingRow">
        <div class="settingRowText">
          <span id="defaultKernelTitle" class="settingRowTitle">默认内核</span>
          <span class="settingRowDesc">打开工程和新建对话时使用</span>
        </div>
        <div class="settingRowControl">
          <selectBox
            class="defaultKernelSelect"
            :modelValue="kernelPrefs.default"
            aria-labelledby="defaultKernelTitle"
            @change="value => setDefaultKernel(value as HarnessKernelFamily | '')">
            <selectOption label="沿用上次使用的" value="" />
            <selectOption v-for="item in shownFamilies" :key="item.id" :label="item.id === 'claudeCode' ? 'Claude Code（远程）' : item.label" :value="item.id" />
          </selectBox>
        </div>
      </div>

      <div v-if="!kernels.some(item => item.kernel === 'claude')" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">Claude Code</span>
          <span class="settingRowDesc">在远程主机上使用{{ hiddenNote("claudeCode") }}</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch v-bind="shownSwitch('claudeCode', 'Claude Code')" @change="value => setKernelShown('claudeCode', value)" />
        </div>
      </div>
    </template>

    <div v-for="item in kernels" :key="item.kernel" class="settingRow" :data-kernel="item.kernel">
      <div class="settingRowText">
        <span class="settingRowTitle">{{ item.label }}<span v-if="item.version" class="kernelVersion">{{ item.version }} · {{ compatibilityLabel(item.compatibility) }}</span></span>
        <span class="settingRowDesc" :class="{ kernelError: isFailed(item) }" aria-live="polite">{{ describeKernel(item) }}{{ isRunning(item) || isFailed(item) ? "" : hiddenNote(item.kernel) }}</span>
        <span v-if="offeredVersion(item) && kernelUpdatePrefs.ignored[item.kernel] === offeredVersion(item)" class="settingRowDesc">已忽略此次提醒</span>
        <progressBar
          v-if="isRunning(item)"
          class="kernelProgress"
          :percentage="jobPercent(item.job)"
          :indeterminate="!item.job?.total"
          :showText="false"
          :strokeWidth="4" />
      </div>
      <div class="settingRowControl">
        <actionButton
          v-if="isRunning(item)"
          variant="secondary"
          size="medium"
          compactTouch
          :disabled="!item.job?.cancellable"
          @click="post('cancel', { kernel: item.kernel })">取消</actionButton>
        <actionButton
          v-else-if="installAction(item)"
          :variant="item.path ? 'secondary' : 'brand'"
          size="medium"
          compactTouch
          @click="installing = item">{{ installAction(item) }}</actionButton>
        <dropdownMenu trigger="click" placement="bottom-end" @command="command => runCommand(item, command)">
          <actionButton size="medium" iconOnly compactTouch :aria-label="`${item.label} 更多操作`">
            <icon-dots :size="16" aria-hidden="true" />
          </actionButton>
          <template #dropdown>
            <dropdownItem command="details">查看兼容详情</dropdownItem>
            <dropdownItem command="notes">查看官方更新</dropdownItem>
            <dropdownItem command="check" :disabled="checking || isRunning(item)">重新检测</dropdownItem>
            <dropdownItem v-if="offeredVersion(item)" command="ignore">
              {{ kernelUpdatePrefs.ignored[item.kernel] === offeredVersion(item) ? "恢复此版本提醒" : "忽略此版本" }}
            </dropdownItem>
            <dropdownItem command="restart" :disabled="isRunning(item) || !item.path">重启内核</dropdownItem>
            <dropdownItem command="feedback">反馈兼容问题</dropdownItem>
            <dropdownItem command="log" :disabled="!item.job?.log.length">查看日志</dropdownItem>
            <template v-if="item.dsh">
              <dropdownItem
                v-if="item.dsh.active && item.dsh.existing?.supported"
                command="useExisting"
                divided
                :disabled="isRunning(item)">改用原有的 {{ item.dsh.existing.version }}</dropdownItem>
              <dropdownItem
                v-for="version in item.dsh.managed.filter(entry => entry !== item.dsh?.active && item.dsh?.supported.includes(entry))"
                :key="`use-${version}`"
                :command="`use:${version}`"
                :disabled="isRunning(item)">改用 Coda 安装的 {{ version }}</dropdownItem>
              <dropdownItem
                v-for="version in item.dsh.managed.filter(entry => entry !== item.dsh?.active)"
                :key="`remove-${version}`"
                :command="`remove:${version}`"
                danger
                :disabled="isRunning(item)">删除 Coda 安装的 {{ version }}</dropdownItem>
            </template>
          </template>
        </dropdownMenu>
        <template v-if="item.kernel === 'claude' && hasHarness">
          <label class="locationSwitch">
            本机
            <toggleSwitch v-bind="shownSwitch('claude', '本机 Claude Code')" @change="value => setKernelShown('claude', value)" />
          </label>
          <label class="locationSwitch">
            远程主机
            <toggleSwitch v-bind="shownSwitch('claudeCode', '远程 Claude Code')" @change="value => setKernelShown('claudeCode', value)" />
          </label>
        </template>
        <toggleSwitch v-else v-bind="shownSwitch(item.kernel, item.label)" @change="value => setKernelShown(item.kernel, value)" />
      </div>
    </div>

    <template v-if="harnessAvailable">
      <div class="settingSubTitle kernelsHead">
        <span>Harness · 通用 ACP</span>
        <div class="registryActions">
          <actionButton size="small" compactTouch :disabled="Boolean(registryBusy)" @click="discover('local')">本机清单</actionButton>
          <actionButton size="small" compactTouch :disabled="Boolean(registryBusy)" @click="discover('official')">ACP 官方目录</actionButton>
        </div>
      </div>
      <inlineAlert v-if="registryError" :title="registryError" type="error" showIcon />
      <div v-for="item in registered" :key="item.kernel" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ item.label }}<span class="kernelVersion">{{ item.version }}</span></span>
          <span class="settingRowDesc registryProgram">{{ describeEntry(item) }}{{ hiddenNote(item.kernel) }}</span>
          <span v-if="updates.has(item.kernel)" class="settingRowDesc">可更新到 {{ updates.get(item.kernel)?.version || "新的本机登记" }}</span>
        </div>
        <div class="settingRowControl">
          <actionButton
            v-if="updates.has(item.kernel)"
            size="small"
            variant="secondary"
            :disabled="Boolean(registryBusy)"
            @click="updateEntry(item)">更新</actionButton>
          <actionButton v-if="updates.has(item.kernel)" size="small" @click="toggleIgnore(item.kernel, updates.get(item.kernel)?.revision)">
            {{ kernelUpdatePrefs.ignored[item.kernel] === updates.get(item.kernel)?.revision ? "恢复提醒" : "忽略" }}
          </actionButton>
          <actionButton size="small" @click="reportKernelIssue({ vendor: item.kernel, version: item.version, stage: 'settings' })">反馈</actionButton>
          <actionButton size="small" iconOnly :disabled="Boolean(registryBusy)" :aria-label="`移除 ${item.label}`" @click="changeEntry(item, 'remove')">
            <icon-trash :size="16" aria-hidden="true" />
          </actionButton>
          <toggleSwitch v-bind="shownSwitch(item.kernel, item.label)" @change="value => setKernelShown(item.kernel, value)" />
        </div>
      </div>
      <div v-if="registryBusy" class="settingRowDesc" role="status">{{ registryBusy }}</div>
      <div v-if="manifest" class="settingRowText">
        <span class="settingRowDesc registryProgram">{{ manifest }}</span>
        <span class="settingRowDesc">清单为 JSON 数组，每项含 id、name 和 program 绝对路径。id 以小写字母开头，可含数字和短横线。可选的 args 数组最多两项，支持 acp、--acp、--stdio、--experimental-acp、--acp-server。保存后再次点击「本机清单」。</span>
      </div>
      <div v-for="item in additions" :key="item.kernel" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ item.label }}</span>
          <span class="settingRowDesc registryProgram">{{ describeEntry(item) }}</span>
        </div>
        <div class="settingRowControl">
          <actionButton size="small" variant="secondary" :disabled="Boolean(registryBusy)" @click="changeEntry(item, 'register')">
            {{ item.source === "npm" ? "安装" : "登记" }}
          </actionButton>
        </div>
      </div>
    </template>

    <template v-if="dshReady && shownPlugins.length">
      <div class="settingSubTitle">DeepSeek Harness 插件</div>
      <div v-for="plugin in shownPlugins" :key="`${plugin.profile}/${plugin.name}`" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ plugin.name }}<span v-if="plugin.version" class="kernelVersion">{{ plugin.version }}</span></span>
          <span class="settingRowDesc">{{ describePlugin(plugin) }}</span>
        </div>
        <div class="settingRowControl">
          <template v-if="plugin.profile === codaProfile">
            <actionButton v-if="plugin.registry" variant="secondary" size="medium" compactTouch :disabled="dshBusy" @click="changePlugin(plugin, 'update')">更新</actionButton>
            <actionButton size="medium" iconOnly compactTouch :disabled="dshBusy" :aria-label="`移除 ${plugin.name}`" @click="changePlugin(plugin, 'remove')">
              <icon-trash :size="16" aria-hidden="true" />
            </actionButton>
          </template>
          <actionButton v-else variant="secondary" size="medium" compactTouch :disabled="dshBusy" @click="changePlugin(plugin, 'import')">导入</actionButton>
        </div>
      </div>
    </template>

    <kernelInstallDialog :item="installing" @close="installing = undefined" @install="post('install', $event)" />

    <modalDialog v-model="detailsVisible" :title="`${detailsItem?.label ?? ''} 兼容详情`" width="460px">
      <div v-if="detailsItem" class="kernelDetails">
        <div v-if="detailsItem.version">
          <strong>当前版本 {{ detailsItem.version }} · {{ compatibilityLabel(detailsItem.compatibility) }}</strong>
          <p>{{ compatibilityDetails(detailsItem.compatibility) || describeKernel(detailsItem) }}</p>
        </div>
        <p v-if="detailsItem.recommended && detailsItem.kernel !== 'dsh'">推荐版本 {{ detailsItem.recommended }}</p>
        <p v-if="detailsItem.release.upstream">官方发布 {{ detailsItem.release.upstream }}</p>
        <p v-if="detailsItem.release.channel">{{ sourceLabel(detailsItem.source) }} · {{ detailsItem.release.channel }}</p>
        <div v-if="detailsItem.latest && detailsItem.latest !== detailsItem.version">
          <strong>{{ detailsItem.kernel === "dsh" ? "推荐版本" : "更新目标" }} {{ detailsItem.latest }} · {{ compatibilityLabel(detailsItem.candidate) }}</strong>
          <p v-if="compatibilityDetails(detailsItem.candidate)">{{ compatibilityDetails(detailsItem.candidate) }}</p>
        </div>
        <p v-if="detailsItem.release.failed">部分版本信息未能取得，请稍后手动检查。</p>
        <actionButton @click="feedbackFromDetails">反馈兼容问题</actionButton>
      </div>
    </modalDialog>

    <modalDialog v-model="logVisible" :title="`${logItem?.label ?? ''} 日志`" width="640px">
      <pre class="kernelLog">{{ logItem?.job?.log.join("\n") }}</pre>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconDots, IconTrash } from "@tabler/icons-vue";
import { isGenericAcpVendor, type GenericAcpVendor } from "@coda/contracts/harnessAcp";
import type {
  AcpCandidates, AcpRegistry, AcpRegistryChange, AcpRegistryEntry,
  HarnessKernelFamily, KernelInfo, KernelPlugin, KernelPluginRequest,
} from "@coda/contracts/harnessKernels";
import kernelInstallDialog from "@/components/kernels/kernelInstallDialog.vue";
import actionButton from "@coda/ui/actionButton";
import { confirmDialog } from "@/components/ui/confirmDialog";
import dropdownItem from "@coda/ui/dropdownItem";
import dropdownMenu from "@coda/ui/dropdownMenu";
import inlineAlert from "@coda/ui/inlineAlert";
import modalDialog from "@coda/ui/modalDialog";
import progressBar from "@coda/ui/progressBar";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@coda/ui/toggleSwitch";
import { appProduct } from "@/lib/appProduct";
import { harnessAvailable } from "@/lib/appMode";
import { openExternalUrl } from "@/lib/externalLinks";
import { clearRegistryUpdate, ignoreUpdate, kernelUpdatePrefs, offeredVersion, registryUpdates, setUpdatePrefs } from "@/lib/kernelUpdates";
import { reportKernelIssue } from "@/lib/kernelFeedback";
import { kernelRequest } from "@/lib/kernelAcp";
import { forgetRegisteredKernel, kernelFamilies, kernelPrefs, kernelRegistry, setDefaultKernel, setKernelShown } from "@/lib/kernelPrefs";
import { compatibilityDetails, compatibilityLabel, sourceLabel, describeKernel, installAction, isFailed, isRunning, jobPercent, useLocalKernels } from "@/lib/localKernels";

const props = defineProps<{ visible?: boolean }>();

const hasHarness = appProduct !== "science";
const codaProfile = "acp";
const plugins = ref<KernelPlugin[]>([]);
const loading = ref(false);
const { kernels, checking, error, disposed, request, load, post } = useLocalKernels(() => props.visible !== false, loadPlugins);

type Registered = AcpRegistryEntry & { kernel: GenericAcpVendor };
const registered = ref<Registered[]>([]);
const candidates = ref<Registered[]>([]);
const registryBusy = ref("");
const registryError = ref("");
const manifest = ref("");
let readSequence = 0;
const updates = computed(() => new Map([...candidates.value, ...registryUpdates.value.filter(generic)].filter(item =>
  registered.value.some(current => current.kernel === item.kernel && current.revision !== item.revision),
).map(item => [item.kernel, item])));
const additions = computed(() => candidates.value.filter(item => !registered.value.some(current => current.kernel === item.kernel)));

function generic(item: AcpRegistryEntry): item is Registered {
  return isGenericAcpVendor(item.kernel);
}

function describeEntry(item: Registered) {
  const program = item.source === "npm" ? `${item.program}@${item.version}` : item.program;
  return [program, ...item.args].join(" ");
}

async function readRegistry() {
  const sequence = ++readSequence;
  const data = await kernelRequest<AcpRegistry>("GET", "/registry");
  if (sequence === readSequence && !disposed()) registered.value = data.kernels.filter(generic);
}

async function discover(source: "official" | "local") {
  if (registryBusy.value || checking.value) return;
  registryBusy.value = source === "local" ? "正在读取清单…" : "正在读取 ACP 官方目录…";
  registryError.value = "";
  manifest.value = "";
  candidates.value = [];
  try {
    await readRegistry();
    const result = await request<AcpCandidates>(source === "local" ? "/registry" : "/registry?source=official");
    if (source === "local") manifest.value = result.manifest;
    candidates.value = result.candidates.filter(generic);
    if (source === "official") {
      registryUpdates.value = candidates.value.filter(item =>
        registered.value.some(entry => entry.kernel === item.kernel && item.revision !== entry.revision));
    }
    if (!updates.value.size && !additions.value.length && source === "official") toast.info("目录中暂无可安装的其他版本");
  } catch (cause) {
    registryError.value = (cause as Error).message;
  } finally {
    registryBusy.value = "";
  }
}

async function checkUpdates() {
  if (registryBusy.value || checking.value) return;
  candidates.value = candidates.value.filter(item => item.source !== "npm");
  await load("force");
}

function updateEntry(item: Registered) {
  const update = updates.value.get(item.kernel);
  if (update) void changeEntry(update, "register");
}

async function changeEntry(item: Registered, action: "register" | "remove") {
  if (registryBusy.value) return;
  const current = registered.value.find(entry => entry.kernel === item.kernel);
  const removing = action === "remove";
  const verb = removing ? "移除" : current ? "更新" : item.source === "npm" ? "安装" : "登记";
  const details = removing
    ? "移除登记会断开该内核的空闲连接，已安装的文件和会话索引会保留。"
    : "这是第三方程序，使用时会以你的系统权限运行并访问所选工程。请核对来源和启动参数。";
  const message = [current && !removing ? `原程序 ${describeEntry(current)}` : "", describeEntry(item), details].filter(Boolean).join("\n");
  if (!(await confirmed(message, `${verb} ${item.label}`, verb))) return;
  if (current && kernelRegistry.hasQueue(item.kernel)) {
    registryError.value = `${item.label} 还有待发消息，请先发送或撤回后再${verb}`;
    return;
  }
  registryBusy.value = `正在${verb} ${item.label}…`;
  registryError.value = "";
  try {
    await request("/registry", {
      kernel: item.kernel, revision: item.revision, previous: current?.revision, action,
    } satisfies AcpRegistryChange);
    if (removing) forgetRegisteredKernel(item.kernel, !shownFamilies.value.some(family => family.id !== item.kernel));
    clearRegistryUpdate(item.kernel);
    candidates.value = candidates.value.filter(option => option.kernel !== item.kernel);
    kernelRegistry.revision.value++;
    if (disposed()) return;
    await readRegistry();
    toast.success(`已${verb} ${item.label}`);
  } catch (cause) {
    registryError.value = (cause as Error).message;
    if (disposed()) toast.error(registryError.value);
  } finally {
    registryBusy.value = "";
  }
}

watch(() => harnessAvailable.value && props.visible !== false, active => {
  if (active) void readRegistry().catch((cause: Error) => { registryError.value = cause.message; });
  else {
    readSequence++;
    registered.value = [];
    candidates.value = [];
    manifest.value = "";
    registryError.value = "";
  }
}, { immediate: true });

const isShown = (id: HarnessKernelFamily) => !kernelPrefs.value.hidden.includes(id);
const shownFamilies = computed(() => [
  ...kernelFamilies.filter(item => (item.id !== "grok" && item.id !== "claude") || harnessAvailable.value),
  ...registered.value.map(item => ({ id: item.kernel, label: item.label })),
].filter(item => isShown(item.id)));
const hiddenNote = (id: HarnessKernelFamily) =>
  isShown(id) || (id === "claude" && isShown("claudeCode")) ? "" : "，已在切换条隐藏";

function shownSwitch(id: HarnessKernelFamily, label: string) {
  const shown = isShown(id);
  const last = shown && shownFamilies.value.length === 1;
  return {
    modelValue: shown,
    disabled: last,
    title: last ? "至少保留一个内核" : "在 Harness 切换条显示",
    "aria-label": `在切换条显示 ${label}`,
  };
}

const dsh = computed(() => kernels.value.find(item => item.kernel === "dsh"));
const dshReady = computed(() => Boolean(dsh.value?.available));
const dshBusy = computed(() => Boolean(dsh.value && isRunning(dsh.value)));
// 其他 profile 里 Coda 还没有的插件才列为可导入；纯依赖不是插件，不列。
const shownPlugins = computed(() =>
  plugins.value.filter(item => item.kind !== "dependency" && (item.profile === codaProfile || !item.inCoda)),
);

async function loadPlugins() {
  plugins.value = dshReady.value ? (await request<{ plugins: KernelPlugin[] }>("/plugins")).plugins : [];
}

const installing = ref<KernelInfo>();
const detailsVisible = ref(false);
const detailsKernel = ref("");
const detailsItem = computed(() => kernels.value.find(item => item.kernel === detailsKernel.value));
function feedbackFromDetails() {
  const item = detailsItem.value;
  detailsVisible.value = false;
  if (item) void runCommand(item, "feedback");
}
const logVisible = ref(false);
const logKernel = ref("");
const logItem = computed(() => kernels.value.find(item => item.kernel === logKernel.value));

function toggleIgnore(id: string, version?: string) {
  ignoreUpdate(id, kernelUpdatePrefs.value.ignored[id] === version ? undefined : version);
}

async function runCommand(item: KernelInfo, command: string) {
  const [action, version] = command.split(":");
  if (action === "details") {
    detailsKernel.value = item.kernel;
    detailsVisible.value = true;
  } else if (action === "notes") {
    openExternalUrl(item.release.notes);
  } else if (action === "check") {
    await checkUpdates();
  } else if (action === "ignore") {
    toggleIgnore(item.kernel, offeredVersion(item));
  } else if (action === "feedback") {
    reportKernelIssue({
      vendor: item.kernel, version: item.version, stage: isFailed(item) ? "update" : "settings",
      code: isFailed(item) ? item.job?.code : item.errorCode,
    }, item);
  } else if (action === "log") {
    logKernel.value = item.kernel;
    logVisible.value = true;
  } else if (action === "restart") {
    if (await post("restart", { kernel: item.kernel })) toast.success("已重启，下次对话生效");
  } else if (action === "useExisting") {
    await post("select", {});
  } else if (action === "use") {
    await post("select", { version });
  } else if (action === "remove" && await confirmed(`删除 Coda 安装的 DeepSeek Harness ${version}？历史会话不受影响。`, "删除版本", "删除")) {
    await post("remove", { version });
  }
}

async function confirmed(message: string, title: string, confirmButtonText: string): Promise<boolean> {
  return confirmDialog.confirm(message, title, { confirmButtonText, cancelButtonText: "取消" }).then(() => true, () => false);
}

function describePlugin(plugin: KernelPlugin): string {
  const from = plugin.profile === codaProfile ? "已在 Coda 中" : `来自 ${plugin.profile}`;
  const effect = plugin.kind === "webOnly" ? "主要用于网页界面，在 Coda 里可能没有效果" : plugin.description;
  return [from, effect].filter(Boolean).join("，");
}

async function changePlugin(plugin: KernelPlugin, action: KernelPluginRequest["action"]) {
  const profile = action === "import" ? plugin.profile : undefined;
  const text = {
    import: [`插件的代码会在你的电脑上运行。确认导入 ${plugin.name}？来源：${plugin.origin}`, "导入插件", "导入"],
    update: [`把 ${plugin.name} 更新到最新版？`, "更新插件", "更新"],
    remove: [`从 Coda 中移除 ${plugin.name}？其他地方装的不受影响。`, "移除插件", "移除"],
  }[action] as [string, string, string];
  if (!await confirmed(...text)) return;
  await post("plugins", { action, name: plugin.name, profile } satisfies KernelPluginRequest);
}

// 插件的安装脚本被拦下时单独问一次；只放行这次报告的包。
const askedJobs = new Set<string>();
watch(() => dsh.value?.job, async (job, before) => {
  if (job?.code !== "PLUGIN_BUILD_BLOCKED" || before?.phase !== "running" || !job.plugin || !job.blockedBuilds.length) return;
  const key = `${job.plugin}:${job.blockedBuilds.join(",")}`;
  if (askedJobs.has(key)) return;
  askedJobs.add(key);
  const name = job.plugin;
  const allowBuilds = [...job.blockedBuilds];
  const action = job.action === "pluginUpdate" ? "update" : "import";
  const allowed = await confirmed(`${name} 安装时要运行这些包的脚本：${allowBuilds.join("、")}。脚本会在你的电脑上执行，允许后这些包以后更新也不再询问。只在信任来源时允许。`, "允许安装脚本", "允许并安装");
  askedJobs.delete(key);
  if (allowed) await post("plugins", { action, name, allowBuilds } satisfies KernelPluginRequest);
});

watch(() => props.visible, async visible => {
  if (visible === false) return;
  loading.value = !kernels.value.length;
  await load();
  loading.value = false;
  if (!error.value && !disposed()) await load("1");
}, { immediate: true });
</script>

<style scoped lang="scss">
.kernelsPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .kernelDetails {
    display: grid;
    gap: var(--uiSpace12);
    overflow-wrap: anywhere;

    p { margin: 0; }
  }

  .kernelsHead {
    justify-content: space-between;
  }

  .registryActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .registryProgram {
    overflow-wrap: anywhere;
    user-select: text;
    font-family: var(--uiFontMono);
  }

  .defaultKernelSelect {
    width: 180px;
    max-width: 100%;
  }

  .locationSwitch {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }

  .kernelVersion {
    margin-left: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-variant-numeric: tabular-nums;
  }

  .kernelError {
    color: var(--uiDangerText);
  }

  .kernelProgress {
    max-width: 320px;
    margin-top: var(--uiSpace4);
  }
}

.kernelLog {
  max-height: 50vh;
  margin: 0;
  overflow: auto;
  font-family: var(--uiFontMono);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
