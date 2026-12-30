type ScienceModule = typeof import("@coda/science");

// 禁用时不打包也不提供 @coda/science（由 vite.config.ts 在禁用时替换 scienceSource.ts）。
export function loadScienceModule(): Promise<ScienceModule> {
  return Promise.reject(new Error("当前版本不提供 Coda for Science"));
}
