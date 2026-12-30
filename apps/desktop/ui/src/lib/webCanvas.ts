import type { CanvasOpenRequest } from "@coda/contracts/desktop";
import axios from "axios";
import { h } from "vue";
import { openHarness, workCanvasReady } from "@/components/bot/openHarness";
import webCanvasPrompt from "@/components/webCanvasPrompt.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { settingsStorage } from "@/stores/settings";

const directoryKey = "coda:webCanvasDirectory";

async function selectDirectory() {
  // 选好文件夹才有响应。macOS 的 WebView 对没写超时的请求 60 秒就断开，所以写明等多久。
  const { data } = await axios.post<{ data: { directory: string | null } }>("/api/desktop/selectDirectory", null, { headers: { "x-coda-desktop": "1" }, timeout: 30 * 60_000 });
  return data.data.directory;
}

// 上次的保存位置，文件夹已不在时重新选。
async function savedDirectory(): Promise<string | null> {
  const saved: unknown = JSON.parse(settingsStorage.getItem(directoryKey) ?? "null");
  if (typeof saved !== "string") return null;
  return useWorkspaceFiles(saved).list().then(({ directory }) => directory, () => null);
}

// 网页画布经 coda://canvas 请求在本机打开：主人确认来源与保存位置后，下载项目包存成新工程，再进入 Work 画布。
export async function openWebCanvas({ url, name }: CanvasOpenRequest) {
  if (!workCanvasReady()) return;
  let directory = await savedDirectory();
  const choose = async () => directory = await selectDirectory() ?? directory;
  const confirmed = await confirmDialog.confirm(
    h(webCanvasPrompt, { name, host: new URL(url).host, directory, choose }),
    "在 Work 中打开画布",
    { confirmButtonText: "打开", cancelButtonText: "取消", closeOnClickModal: false },
  ).then(() => true, () => false);
  if (!confirmed || !(directory ?? await choose())) return;
  const parent = directory!;
  const loading = toast({ message: "正在接收网页画布…", duration: 0 });
  let project: string;
  try {
    project = (await useWorkspaceFiles(parent).cloneProject({ url, name })).directory;
  } finally {
    loading.close();
  }
  settingsStorage.setItem(directoryKey, JSON.stringify(parent));
  await openHarness({ directory: project, name });
}
