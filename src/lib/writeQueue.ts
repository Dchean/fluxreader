/** 串行写队列（单链）：按入队序逐笔执行；单笔失败透传给调用方且不中断后续链。 */
export interface SerialWriteQueue {
  enqueue<T>(op: () => Promise<T>): Promise<T>;
  awaitFrontier(): Promise<void>;
  /** 仅测试复位：重建空闲尾节点（生产路径不得调用）。 */
  reset(): void;
}

export function createSerialQueue(): SerialWriteQueue {
  let tail: Promise<void> = Promise.resolve();
  return {
    enqueue<T>(op: () => Promise<T>): Promise<T> {
      const run = tail.then(op, op);
      tail = run.then(
        () => undefined,
        () => undefined,
      );
      return run;
    },
    awaitFrontier(): Promise<void> {
      return tail;
    },
    reset(): void {
      tail = Promise.resolve();
    },
  };
}

/** 按键串行写队列：同键严格串行、跨键独立并发，支持单笔锁定多键与前沿等待。 */
export interface KeyedWriteQueue {
  enqueue<T>(keys: readonly string[], op: () => Promise<T>): Promise<T>;
  awaitFrontier(keys?: readonly string[]): Promise<void>;
  /** 仅测试复位：清空键尾表（生产路径不得调用）。 */
  reset(): void;
}

export function createKeyedWriteQueue(): KeyedWriteQueue {
  const tails = new Map<string, Promise<void>>();
  return {
    enqueue<T>(keys: readonly string[], op: () => Promise<T>): Promise<T> {
      const uniqueKeys = keys.length <= 1 ? keys : [...new Set(keys)];
      if (uniqueKeys.length === 0) return op();
      const prevs = uniqueKeys.map((k) => tails.get(k) ?? Promise.resolve());
      const waitPrev = prevs.length === 1 ? prevs[0] : Promise.all(prevs);
      const run = waitPrev.then(op, op);
      const settled = run.then(
        () => undefined,
        () => undefined,
      );
      for (const k of uniqueKeys) {
        tails.set(k, settled);
        void settled.finally(() => {
          if (tails.get(k) === settled) tails.delete(k);
        });
      }
      return run;
    },
    awaitFrontier(keys?: readonly string[]): Promise<void> {
      const targets = keys
        ? keys.map((k) => tails.get(k)).filter((p): p is Promise<void> => p !== undefined)
        : [...tails.values()];
      if (targets.length === 0) return Promise.resolve();
      return Promise.all(targets).then(() => undefined);
    },
    reset(): void {
      tails.clear();
    },
  };
}
