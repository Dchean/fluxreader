import { bindImageCapacityListener } from './lib/imageProxy';
import { create } from 'zustand';
import type { AppState } from './store/types';
import { bindAppStore } from './store/storeRef';
import { bindFlagHistoryPruner } from './store/optimisticArticleState';
import { bindBodyCacheNotify, getBodyEntry } from './store/bodyCache';
import { createNavSlice } from './store/slices/nav';
import { createReaderSlice } from './store/slices/reader';
import { createAiSlice } from './store/slices/ai';
import { createBootstrapSlice } from './store/slices/bootstrap';
import { createPlayerSlice } from './store/slices/player';
import { createUiSlice } from './store/slices/ui';
import { createSyncSlice } from './store/slices/sync';
import { createLocalLibrarySlice } from './store/slices/localLibrary';
import { createFeedsSlice } from './store/slices/feeds';
import { createSettingsSlice } from './store/slices/settings';
import { bindExternalOpenFailureHandler } from './lib/external';
import { bindAiCacheInvalidationHandler } from './lib/api';

/* ============================================================
   全局客户端状态机 —— 对应规范 §2.2 + 原型交互引擎

   设计原则：
   1. store 只放「被跨组件共享的可变状态」与 action；派生数据
      （过滤/排序后的列表、计数）由 selector 钩子在组件层计算，
      避免每次渲染都全量重算。
   2. 条目数据（articles by layout）放在 store 里而不是
      模块级可变数组：消除 splice 副作用，任何变更都走 set()，
      React 才能可靠地重渲染（Tauri 环境下由 SQLite 快照整体替换）。
   3. 导航类 action 统一重置「已读保留快照」，保证未读筛选语义。

   本文件只做组合：状态与 action 按领域拆到 src/store/slices/*.ts，
   每个 slice 是 StateCreator<AppState, [], [], XxxSlice>。各 slice 的键集
   两两不相交（用 Pick<AppState, …> 声明，见各文件），因此这里的展开顺序
   不参与任何取值——不会出现同名 key 被后展开的 slice 覆盖。
   ============================================================ */

export { confirmAppliedConfig } from './store/slices/bootstrap';
/* OPT-011 R5：配置应用/上传的协调入口经 store 公开面导出——组件一律经本模块
   （测试工具链把 src/store.ts 别名到唯一 store 实例）消费协调协议，避免深层
   子路径在别名体系下形成第二个协议实例（写队列/屏障必须与 store 的写入口同一份）。 */
export {
  awaitAiWriteFrontier,
  enqueueAiConfigWrite,
  markAiConfigUnconfirmed,
  runConfigApplyBarrier,
} from './store/aiConfigWrites';
/* OPT-008B R3（P2-N3）：app_settings 的写前沿 / 应用边界 / 真实回读与未确认
   标记——与 AI 协议同构的最小协调面（独立模块状态，不复制 AI 内核）。 */
export {
  awaitAppSettingsWriteFrontier,
  markAppSettingsUnconfirmed,
  readBackAppliedAppSettings,
  runAppSettingsApplyBoundary,
} from './store/slices/settings';

/* Note: 为何按领域拆 slice（而不是像后端那样按文件搬函数），以及键集如何保证不重不漏：
   slice 类型写成 Pick<AppState, …>，9 个 Pick 的并集必须恰好等于 AppState ——
   少一个键组合结果就不再是 AppState、多一个键触发多余属性检查，两者都由 tsc -b 拦下；
   正文是逐行搬移（所有 slice 的非空行多重集与原文完全相等，非重写）。
   完整取舍、替代方案与核验方式见本任务实施报告 §1/§3。 */
export const useAppStore = create<AppState>((...a) => ({
  ...createNavSlice(...a),
  ...createReaderSlice(...a),
  ...createAiSlice(...a),
  ...createBootstrapSlice(...a),
  ...createPlayerSlice(...a),
  ...createUiSlice(...a),
  ...createSyncSlice(...a),
  ...createLocalLibrarySlice(...a),
  ...createFeedsSlice(...a),
  ...createSettingsSlice(...a),
}));

/* 注入 store 句柄：供跨 slice 的模块级 helper（视图缓存、标读/收藏收口、
   同步活动）读写。与原实现时序一致——模块求值期不会调用它们。 */
bindAppStore(useAppStore);
bindFlagHistoryPruner(useAppStore);
// One scalar wake-up on saturated→available, not one transport waiter per component.
bindImageCapacityListener(() => useAppStore.setState(s => ({ mediaCapacityRevision: s.mediaCapacityRevision + 1 })));
bindExternalOpenFailureHandler((message) => useAppStore.getState().showToast(message));
bindAiCacheInvalidationHandler(() => useAppStore.setState((s) => ({ aiStatusRevision: s.aiStatusRevision + 1 })));

/* TASK-122：注入 bodyById 写入通知——模块级正文/AI 缓存的每次真实写入 bump
   AppState.bodyCacheNonce，使经 useAppStore 订阅 entryNeedsHydration /
   selectArticleBody 的组件在记录变化时重算 selector（机制见 bodyCache.ts
   「写入通知」节）。 */
bindBodyCacheNotify((changedId, safeTranslation) => useAppStore.setState((s) => {
  // 按本次变动的实体投影草稿归属：安全水合解除raw，未水合行的raw回退
  // 进缓存时仍须保持raw。只写store、不回写bodyCache，无通知递归；摘要不改翻译owner。
  const raw = { ...s.rawTranslatedIds };
  let entries = s.entries;
  let changed = false;
  for (const id of changedId ? [changedId] : Object.keys(raw)) {
    const body = getBodyEntry(id);
    // 只有曾持草稿的行保留过渡镜像；缓存接管为安全产物后同时转交值/签名/归属，
    // 防后续LRU/释放回退到旧未消毒文本。普通已水合行不复制正文/产物。
    if (safeTranslation && body && body.translationDraftOwner === undefined && entries.some((e) => e.id === id && e.translationDraftOwner)) {
      entries = entries.map((e) => e.id === id && e.translationDraftOwner
        ? { ...e, translatedContent: body.translatedContent, translatedSig: body.translatedSig, translationDraftOwner: undefined }
        : e);
    }
    const draft = body ? body.translationDraftOwner : s.entries.find((e) => e.id === id)?.translationDraftOwner;
    if (draft && !raw[id]) { raw[id] = true; changed = true; }
    else if (!draft && raw[id]) { delete raw[id]; changed = true; }
  }
  return { bodyCacheNonce: s.bodyCacheNonce + 1, ...(changed ? { rawTranslatedIds: raw } : {}),
    ...(entries !== s.entries ? { entries } : {}),
  };
}));

export * from './store/selectors';

/* OPT-013 B3：AI 五态单点真值——判定与生成入口/在途表同一 slice，Reader 与卡片
   一律经本导出消费（不在组件内复制判定逻辑）。 */
export { selectAiProductState, selectAiStatusInput, selectAiCacheStatus, selectAiGenerationInput, sameAiGenerationInput } from './store/slices/ai';
export type { AiProductState } from './store/slices/ai';

export type { AppState, AiCacheStatus, AiProductKind, PodcastPlayerState, SettingsState, ToastMessage, AppErrorEntry } from './store/types';

/* OPT-017E：错误中心上限常量（ui slice 是唯一来源；面板提示直接消费，
   不在组件里复制数字）。 */
export { ERROR_CENTER_MAX } from './store/slices/ui';
/* OPT-018：toast 退场定时器清理入口——组件回归夹具经本模块（dist-test/store.js
   的唯一 store 实例）调用，避免深层子路径在别名体系下形成第二个模块实例。 */
export { clearToastTimers } from './store/slices/ui';

