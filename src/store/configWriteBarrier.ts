/** 可重入配置写屏障（纯无状态工厂）：
 *  - 入口同步捕获「前一屏障的 gate + 进入时已存在的写前沿」，发布 ownGate；
 *  - 发布后发出的新写通过 captureGate() 排在本屏障之后（乐观 UI 不受阻）；
 *  - 屏障只等进入时已存在的前沿，绝不等待后发写，拓扑严格无环无自锁；
 *  - finally 仅在自身仍为最新尾门（gate === ownGate）时清门，ownGate 恒释放。 */
export interface ConfigWriteBarrier {
  runBarrier<T>(fn: () => Promise<T>): Promise<T>;
  captureGate(): Promise<void> | null;
  /** 仅测试复位：清除当前门句柄（生产路径不得调用）。 */
  reset(): void;
}

export function createConfigWriteBarrier(captureFrontier: () => Promise<unknown>): ConfigWriteBarrier {
  let gate: Promise<void> | null = null;
  return {
    async runBarrier<T>(fn: () => Promise<T>): Promise<T> {
      const prevGate = gate;
      const frontier = captureFrontier();
      let release!: () => void;
      const ownGate = new Promise<void>((resolve) => {
        release = resolve;
      });
      gate = ownGate;
      try {
        await Promise.all([prevGate ?? Promise.resolve(), frontier.catch(() => undefined)]);
        return await fn();
      } finally {
        if (gate === ownGate) gate = null;
        release();
      }
    },
    captureGate(): Promise<void> | null {
      return gate;
    },
    reset(): void {
      gate = null;
    },
  };
}
