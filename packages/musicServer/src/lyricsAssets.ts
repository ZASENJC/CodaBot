import { resolve } from "node:path";

const assets = new Set(["jaHomophones.txt", "jaReadingsV1.txt", "jaCostsV1.bin"]);
const fromSource = import.meta.path.endsWith(".ts");
// 源码从共享包定位词典，构建产物从同级 lyrics 目录读取。
const root = process.env.CODA_LYRICS_ROOT
  || (fromSource ? resolve(import.meta.dirname, "../../../packages/music/assets/lyrics") : resolve(import.meta.dirname, "lyrics"));

export function lyricsAssetPath(asset: string) {
  if (!assets.has(asset)) throw Object.assign(new Error("歌词资源不存在"), { status: 404 });
  return resolve(root, asset);
}
