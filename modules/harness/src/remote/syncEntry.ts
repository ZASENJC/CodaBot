// 「关联本机工程」的统一入口：远端文件栏右键与终端状态条都经这里请求打开关联弹窗，由弹窗层注册处理函数。
export type SyncDialogRequest = { hostId: string; remotePath: string };

type Handler = (request: SyncDialogRequest) => void;

let handler: Handler | null = null;

/** 弹窗层挂载时注册；返回注销函数。 */
export function onSyncDialogRequest(next: Handler): () => void {
  handler = next;
  return () => {
    if (handler === next) handler = null;
  };
}

/** 请求打开关联弹窗；弹窗层尚未挂载时返回 `false`。 */
export function requestSyncDialog(request: SyncDialogRequest): boolean {
  if (!handler) return false;
  handler(request);
  return true;
}
