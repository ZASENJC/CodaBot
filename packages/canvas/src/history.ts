import { computed, ref, shallowRef } from "vue";

// 仅保留 100 步结构变化。由调用方决定如何保存节点内容、文件及运行时引用。
export function useHistory<Snapshot>() {
  const steps = shallowRef<Snapshot[]>([]);
  const cursor = ref(-1);
  const canUndo = computed(() => cursor.value > 0);
  const canRedo = computed(() => cursor.value < steps.value.length - 1);

  function reset() {
    steps.value = [];
    cursor.value = -1;
  }

  function commit(snapshot: Snapshot) {
    const next = steps.value.slice(Math.max(0, cursor.value - 99), cursor.value + 1);
    next.push(snapshot);
    steps.value = next;
    cursor.value = next.length - 1;
    return next;
  }

  function peek(offset: -1 | 0 | 1 = 0): Snapshot | undefined {
    return steps.value[cursor.value + offset];
  }

  // 异步恢复成功后才提交位置，换工程或分叉时丢弃旧结果。
  function accept(offset: -1 | 1, expected: Snapshot, restored = expected) {
    if (peek(offset) !== expected) return;
    steps.value[cursor.value + offset] = restored;
    cursor.value += offset;
  }

  return { canUndo, canRedo, reset, commit, peek, accept };
}
