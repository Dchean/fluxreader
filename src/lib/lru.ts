export interface LRUMapHooks<V> {
  beforeSet?: (previous: V | undefined, next: V) => V;
  onMutate?: () => void;
}

/** 有界访问刷新 LRU（Map 迭代序 = 插入序；命中移到末尾，超限按最旧淘汰）。 */
export class LRUMap<V> extends Map<string, V> {
  private readonly max: number;
  private readonly beforeSet?: (previous: V | undefined, next: V) => V;
  private readonly onMutate?: () => void;

  constructor(max: number, hooks?: LRUMapHooks<V>) {
    super();
    this.max = max;
    this.beforeSet = hooks?.beforeSet;
    this.onMutate = hooks?.onMutate;
  }

  get(key: string): V | undefined {
    const value = super.get(key);
    if (value !== undefined) {
      super.delete(key);
      super.set(key, value);
    }
    return value;
  }

  set(key: string, value: V): this {
    const next = this.beforeSet ? this.beforeSet(super.get(key), value) : value;
    super.delete(key);
    super.set(key, next);
    while (super.size > this.max) {
      const oldest = super.keys().next();
      if (oldest.done) break;
      super.delete(oldest.value);
    }
    this.onMutate?.();
    return this;
  }

  delete(key: string): boolean {
    const deleted = super.delete(key);
    if (deleted) this.onMutate?.();
    return deleted;
  }

  clear(): void {
    super.clear();
    this.onMutate?.();
  }
}
