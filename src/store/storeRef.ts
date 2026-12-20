import type { StoreApi } from 'zustand';
import type { AppState } from './types';

/** store 句柄：由 store.ts 在 create() 后注入（模块求值期不调用任何 helper）。 */
let appStoreRef: StoreApi<AppState> | undefined;

export function bindAppStore(api: StoreApi<AppState>): void {
  appStoreRef = api;
}

/** store 句柄读取：未注入即显式抛错，将错误固定在模块求值期误用根因处。 */
export function appStore(): StoreApi<AppState> {
  if (!appStoreRef) {
    throw new Error('appStore() 在 bindAppStore() 之前被调用：store 尚未创建（模块求值期不得读写 store）');
  }
  return appStoreRef;
}
