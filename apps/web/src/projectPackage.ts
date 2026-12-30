import { assetExtension } from "@coda/contracts/projectManifest";
import { Zip, ZipPassThrough } from "fflate";
import type { Board, Card } from "./board";
import { modelOf, pictureOutput, usesCustom, withTexts } from "./generation";
import type { Model } from "./types";

export type PackageFile = { path: string; data: Blob };
type Output = { url: string; mimeType: string };

// 与桌面项目包的上限一致，留出压缩包目录的空间。
export const packageLimit = 500 * 1024 * 1024;

// 桌面节点类型，以及结果所在的输出端口。
const targets = {
  text: { type: "remote-textNode", port: "text" },
  image: { type: "remote-imageNode", port: "image" },
  audio: { type: "remote-audioNode", port: "audio" },
  clip: { type: "remote-videoNode", port: "video" },
  picture: { type: "remote-imageGenerationNode", port: "image" },
  music: { type: "remote-audioGenerationNode", port: "audio" },
  video: { type: "remote-videoGenerationNode", port: "video" },
};
const mimeAliases: Record<string, string> = { "audio/mp3": "audio/mpeg", "audio/x-m4a": "audio/mp4", "audio/x-wav": "audio/wav" };

function mimeTypeOf(blob: Blob) {
  const base = blob.type.split(";")[0]!.trim().toLowerCase();
  return mimeAliases[base] ?? base;
}

const finite = (value?: number) => Number.isFinite(value) ? value : undefined;

// 生成参数换成桌面节点的字段。
function settings(card: Card, models: Model[], sources: Card[]) {
  const { kind, params } = card;
  const { prompt } = params;
  const model = modelOf(card, models);
  const modelId = model?.modelId ?? params.modelId;
  const duration = finite(params.duration);
  const promptModel = prompt.split("\n").map(text => [{ type: "Write", text }]);
  if (kind === "picture") {
    const { size = "", ratio = "" } = model ? pictureOutput(params, model) : params;
    return { prompt, promptModel, model: modelId, size, ratio };
  }
  if (kind === "video") {
    return {
      prompt, promptModel, model: modelId, duration,
      resolution: params.resolution ?? "", ratio: params.ratio, mode: params.videoMode ?? "",
      generateAudio: params.generateAudio ?? true,
    };
  }
  if (kind !== "music") return {};
  const { title, style, lyrics, negativeTags, vocalGender, instrumental, variantId } = params;
  const custom = usesCustom(card, model);
  // 桌面的音乐创作只读草稿，不读连接的文本，所以与网页提交时一样并入正文。
  // 当前模式不会提交的内容也留在草稿里，在桌面切换模式后还在。支持参考音源的灵感模式把输入当作风格，
  // 桌面还会一并提交歌词，网页不会，所以这时只带输入。
  const words = custom ? { prompt, style: withTexts(style, sources), lyrics, vocalGender: vocalGender || undefined }
    : model?.music?.sources.max ? { style: withTexts(prompt, sources) }
    : { prompt: withTexts(prompt, sources), style, lyrics };
  return {
    audioTab: "music", musicMode: true,
    musicDraft: { op: "generate", mode: custom ? "custom" : "simple", modelId, variantId, instrumental, duration, title, negativeTags, ...words },
  };
}

// 把浏览器画布换成桌面工程：工作台 JSON 加 assets 素材。工程清单由桌面首次打开时新建。
// 桌面只认这里列出的字段（crates/codaRuntime/src/routes/files/webCanvas.rs），多一个都会拒绝导入，改动时两边同改。
export function projectFiles(board: Board, models: Model[]): PackageFile[] {
  const files: PackageFile[] = [];
  const cards = new Map(board.nodes.map(node => [node.id, { card: node.data!, id: crypto.randomUUID() }]));
  const nodes = board.nodes.map(node => {
    const { card, id } = cards.get(node.id)!;
    const { type, port } = targets[card.kind];
    const save = (blob: Blob, name: string): Output => {
      const mimeType = mimeTypeOf(blob);
      const url = `assets/${id}/${name}.${assetExtension(mimeType)}`;
      files.push({ path: url, data: blob });
      return { url, mimeType };
    };
    const source = card.file ?? card.image;
    const results = card.outputs.map((blob, index) => save(blob, `output-${index + 1}`));
    const selected = card.outputIndex ?? results.length - 1;
    const value = card.kind === "text" ? card.params.prompt : source ? save(source, "source") : results[selected];
    const songs = card.kind === "music" && results.length ? {
      musicResult: { kind: "media", assets: results.map(({ url, mimeType }) => ({ path: url, mimeType, mediaType: "audio", music: { title: card.params.title } })) },
      musicSelected: selected,
    } : {};
    const sources = board.edges.filter(edge => edge.target === node.id).flatMap(edge => cards.get(edge.source)?.card ?? []);
    const { width, height } = (node.style ?? {}) as { width?: string; height?: string };
    const { colorIndex } = node as { colorIndex?: number };
    return {
      id, type, position: node.position, style: { width, height }, serial: card.serial, colorIndex, cardScale: 1.25,
      data: {
        label: node.label, ...settings(card, models, sources), ...songs,
        outputs: value === undefined ? {} : { [port]: { dataType: port === "text" ? "STRING" : port.toUpperCase(), value } },
      },
    };
  });
  const edges = board.edges.flatMap(edge => {
    const from = cards.get(edge.source);
    const to = cards.get(edge.target);
    if (!from || !to) return [];
    return { id: crypto.randomUUID(), source: from.id, sourceHandle: targets[from.card.kind].port, target: to.id, targetHandle: "in" };
  });
  const { nextSerial: nextNodeSerial, viewport } = board;
  const canvas = { codaCanvas: true, nextNodeSerial, data: { nextNodeSerial }, nodes, edges, viewport };
  files.unshift({ path: "工作台1.json", data: new Blob([JSON.stringify(canvas, null, 2)]) });
  return files;
}

const step = 1024 * 1024;

// 边读素材边打包，分块交出，内存里始终只有一块。媒体本身已压缩，这里只存储。
export async function* packageParts(files: PackageFile[], partSize: number) {
  let chunks: Uint8Array<ArrayBuffer>[] = [];
  let size = 0;
  const zip = new Zip((error, chunk) => {
    if (error) throw error;
    chunks.push(chunk as Uint8Array<ArrayBuffer>);
    size += chunk.length;
  });
  function take() {
    const part = new Blob(chunks, { type: "application/octet-stream" });
    chunks = [];
    size = 0;
    return part;
  }
  for (const { path, data } of files) {
    const entry = new ZipPassThrough(path);
    zip.add(entry);
    for (let offset = 0, last = false; !last; offset += step) {
      last = offset + step >= data.size;
      entry.push(new Uint8Array(await data.slice(offset, offset + step).arrayBuffer()), last);
      // 预留一次读取的数据和文件头，任何一块都不超过上限。
      if (size > partSize - 2 * step) yield { data: take(), last: false };
    }
  }
  zip.end();
  yield { data: take(), last: true };
}
