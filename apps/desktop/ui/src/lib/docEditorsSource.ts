// 首次打开文档时加载共享编辑器。
export function loadDocEditorsModule() {
  return import("@coda/doc-editors");
}

export function loadDocViewerModule() {
  return import("@coda/doc-editors/viewer");
}
