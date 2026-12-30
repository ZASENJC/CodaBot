type Request = { requestId: string };

export interface CanvasMediaHost<Model, Pending extends Request, Input, Result, Recovery = Result> {
  listModels: (signal?: AbortSignal) => Promise<Model[]>;
  submit: (task: Pending, input: Input, signal: AbortSignal) => Promise<Result>;
  resume: (task: Pending, signal: AbortSignal) => Promise<Recovery>;
}

// 每个节点或账号会话独立持有。续查只接收任务标识，无法隐式重发生成参数。
export function createMediaClient<Model, Pending extends Request, Input, Result, Recovery = Result>(
  host: CanvasMediaHost<Model, Pending, Input, Result, Recovery>,
) {
  const running = new Set<string>();
  async function run<T>(task: Pending, signal: AbortSignal, execute: () => Promise<T>) {
    signal.throwIfAborted();
    const { requestId } = task;
    if (running.has(requestId)) throw new Error("该任务正在处理中");
    running.add(requestId);
    try {
      const result = await execute();
      signal.throwIfAborted();
      return result;
    } finally {
      running.delete(requestId);
    }
  }

  return {
    listModels: host.listModels,
    submit: (task: Pending, input: Input, signal: AbortSignal) =>
      run(task, signal, () => host.submit(task, input, signal)),
    resume: (task: Pending, signal: AbortSignal) =>
      run(task, signal, () => host.resume(task, signal)),
  };
}
