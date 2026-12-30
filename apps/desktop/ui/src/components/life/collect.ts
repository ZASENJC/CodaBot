import { onBeforeUnmount } from "vue";
import type { LifeEntry, LifeUpload } from "@coda/contracts/clientPolicy";
import { onFileDrop } from "@/lib/fileDrop";
import { toast } from "@/components/ui/toast";
import { createLifeWriter, lifeRequest } from "./records";

const maxSize = 16 * 1024 * 1024;
export function readBase64(file: File): Promise<string> {
  if (!file.size || file.size > maxSize) throw new Error("请选择 16 MB 以内的非空文件");
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",")[1]);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

export function saveDownload(data: string, name: string, mime?: string) {
  const link = document.createElement("a");
  const bytes = Uint8Array.from(atob(data), c => c.charCodeAt(0));
  link.href = URL.createObjectURL(new Blob([bytes], { type: mime }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
}

export async function downloadAsset(item: LifeEntry) {
  if (!item.asset || !item.id) return;
  try {
    const { file } = await lifeRequest({ action: "attachment", text: item.id });
    if (!file) throw new Error("附件已失效");
    saveDownload(file, item.asset.name, item.asset.mime);
  } catch (error) { toast.error(error instanceof Error ? error.message : "读取附件失败"); }
}

export function useCollection(accept: (rows: LifeEntry[], upload: LifeUpload, matches: string[]) => void, enabled: () => boolean) {
  let processing = false;
  let closed = false;
  async function collect(file: File) {
    if (processing || closed || !enabled()) return;
    processing = true;
    try {
      const upload = { name: file.name, content: await readBase64(file) };
      const text = /\.(txt|md)$/i.test(file.name) ? await file.text() : undefined;
      const preview = await lifeRequest({ action: "suggest", upload, text });
      if (!closed && enabled()) accept(preview.items, upload, preview.conflicts);
    } catch (error) { toast.error(error instanceof Error ? error.message : "无法识别附件"); }
    finally { processing = false; }
  }

  function paste(event: ClipboardEvent) {
    const file = event.clipboardData?.files[0];
    if (!file || !enabled()) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    void collect(file);
  }
  window.addEventListener("paste", paste, true);
  const token = crypto.randomUUID();
  const write = createLifeWriter();
  const refresh = () => write({ action: "acceptDrops", text: token }).catch(() => undefined);
  void refresh();
  const timer = window.setInterval(refresh, 15000);
  const stop = onFileDrop(async event => {
    if (event.phase !== "drop" || !enabled() || processing) return;
    if (event.paths.length !== 1) { toast.warning("请逐个收纳附件"); return; }
    const source = event.paths[0];
    const name = source.split(/[\\/]/).pop() ?? "";
    const extension = name.match(/\.(png|jpeg|jpg|gif|webp|heic|heif|txt|md|pdf|m4a|wav)$/i)?.[1];
    if (!extension) { toast.warning("请拖入图片、PDF、文本或音频"); return; }
    if (!event.lifeTicket) { toast.warning("请使用附件选择按钮导入文件"); return; }
    try {
      const { file } = await lifeRequest({ action: "drop", text: event.lifeTicket });
      if (!file) throw new Error("拖入的文件不可用");
      await collect(new File([Uint8Array.from(atob(file), c => c.charCodeAt(0))], name));
    } catch (error) { toast.error(error instanceof Error ? error.message : "拖入失败"); }
  });
  onBeforeUnmount(() => {
    closed = true;
    window.clearInterval(timer);
    void write({ action: "endDrops", text: token }).catch(() => undefined);
    stop();
    window.removeEventListener("paste", paste, true);
  });
  return collect;
}
