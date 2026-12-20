import type { StateCreator } from 'zustand';
import { api, extractError, isTauri } from '../../lib/api';
import { createSerialQueue } from '../../lib/writeQueue';
import type { ViewFilterType } from '../../types';
import { createConfigWriteBarrier } from '../configWriteBarrier';
import { appStore } from '../storeRef';
import {
  DEFAULT_APP_SETTINGS,
  getDefaultSettingsFromSchema,
  getDeviceSettingKeys,
  isValidSetting,
  normalizeStoredSettings,
  sanitizeSettingsPatch,
} from '../settingsValidation';
import type { AppState, SettingsState } from '../types';

/** 设置 slice：设置项初值、乐观更新与启动恢复。
 *
 *  Pick 的键集即本 slice 的全部键；与其它 slice 两两不相交（合起来 = 原 useAppStore 全集）。
 */
export type SettingsSlice = Pick<
  AppState,
  | 'settings'
  | 'updateSettings'
  | 'bootstrapSettings'
>;

/* ============================================================
OPT-008B 设置持久化协议（R1 顺序与确认态；R2 接力；R3 读凭据；R4 时序）；
R5/R7 机制收敛：每笔已校验 patch 由后端事务合并，意图按序，UI 由投影得出

缺陷链（R5 关闭的三个主控真实反例）：
- 反例一：门后 A/B 两笔点击，B 的键被远端新值覆盖时载荷回退用的是「乐观前
  旧本值」——A 的载荷把刚导入的远端键打回旧本地；
- 反例二：回读失败后的校准只覆盖门后写——窗口外普通点击仍以旧全量快照覆盖
  未读回的远端键；
- 反例三：门释放后 A 在网络在途、C 点击「后于门」——B 的发送载荷把 C 的未落定
  意图偷带提交（C 失败后 DB/UI 停在 C 的值）。
共同根：**用「当前乐观全量快照」当每笔载荷**。R5 不再在 gated/非 gated 上各补
特判，统一为：

- 确认基线 base：后端 app_settings 原文（新鲜读取 / 应用回读 / 有界校准可刷新；
  写成功后按提交序推进为该笔 完整 JSON）。`appSettingsBaseKnown` 区分「已知」
  （含已知为空）与「未知」（从未读到 / 应用回读失败）。
- 待写意图 intents：按发起序排队的 `{seq, patch, prev}`（patch=该笔已校验键值，
  prev=乐观前本值仅供显示回退）。
- **每笔发送载荷 = 本笔已校验 patch**，后端在事务内合并当前设置；返回的提交后
  完整 JSON 推进确认基线。不携带其他意图，不覆盖回读之后的远端别键更新。
- **乐观 UI = 当前值叠 base + 按序叠仍有效意图**（`projectSettings`）——回读
  落地/校准/写落定都走同一投影；失败意图出队并按其键回投到 base（无 base 键时
  回 prev），不残留「永远成功」的乐观值。
- 发送前若 base 未知：一次**有界校准读取**，成功即以原文为底；失败→本笔不发送
  （可见失败、不改库、该笔键回显），持续失败由下一次成功读取/重试恢复。
- 写入串行（后写永不先发，A 网络在途时后发请求排队）；成功推进 base；失败如实 toast（每笔一次）。
- 应用边界（runAppSettingsApplyBoundary）：窗口内点击请求排在应用+回读之后
  （乐观落地不受影响）；回读落地=新 base，窗口内点击键由投影自然保留（无需
  专门保留集合）；上传只等发起时前沿（awaitAppSettingsWriteFrontier），不设门。
- 读取凭据（R3/R4 保留）：写序号 + 已发出未落定写数 + 读取发起序号（后发起者
  优先）；bootstrap 先等捕获时写前沿落定（不依赖 IPC FIFO）。
============================================================ */

const appSettingsQueue = createSerialQueue();
const appSettingsBarrier = createConfigWriteBarrier(() => appSettingsQueue.awaitFrontier());
/** 写入发起序号（每笔 updateSettings 推进）——意图序与读取凭据的比较基准。 */
let appSettingsWriteSerial = 0;
/** 已实际发出、尚未落定的写请求数（读取凭据：发起/落地两侧都要求 0）。 */
let appSettingsSentInFlight = 0;
/** 读取发起序号（bootstrap / 应用回读 / 校准共用）——后发起者优先：更早的在途
    读取落地即过期，不得倒灌更晚已被接受的基线。 */
let appSettingsReadSerial = 0;
/** 确认基线对象（后端 app_settings 结构化对象；写成功推进 / 读取与校准刷新）。 */
let confirmedAppSettings: Record<string, unknown> | null = null;
/** 基线是否已知：false = 从未读到或应用回读失败——发送前必须校准，
    校准失败则不发送（不以旧全量覆盖未读回的远端键）。 */
let appSettingsBaseKnown = false;
/** 基线最近一次更新时对应的写入发起序号（noteConfirmedAppSettings 的迟到守卫）。 */
let confirmedAtWriteSerial = 0;
/** 单飞共享读取：并发的 bootstrap/校准复用同一在途 `get_app_settings`（各自凭据判定
    接受与否）；readback 为「应用后的新鲜读取」，强制发起并替换共享槽。 */
let sharedReadPromise: Promise<Record<string, unknown> | null> | null = null;
let sharedReadToken = 0;
let sharedReadIssuedSerial = 0;
let sharedReadIssuedEpoch = 0;
/** 应用代次：应用回读开始 / 基线被判定不可信时推进——使更早发起的共享读取
    对后续等待者失效（不得 join 为新鲜）。 */
let appSettingsAppliedEpoch = 0;

interface SharedRead {
  promise: Promise<Record<string, unknown> | null>;
  token: number;
  issuedSerial: number;
  issuedEpoch: number;
}

function isPlainSettingsObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

/** 读取一次 app_settings（单飞）：force=true 时发起新读取并替换共享槽。 */
function readRawShared(force = false): SharedRead {
  if (!force && sharedReadPromise) {
    return {
      promise: sharedReadPromise,
      token: sharedReadToken,
      issuedSerial: sharedReadIssuedSerial,
      issuedEpoch: sharedReadIssuedEpoch,
    };
  }
  const token = ++appSettingsReadSerial;
  const issuedSerial = appSettingsWriteSerial;
  const issuedEpoch = appSettingsAppliedEpoch;
  const promise = api.getAppSettings();
  sharedReadPromise = promise;
  sharedReadToken = token;
  sharedReadIssuedSerial = issuedSerial;
  sharedReadIssuedEpoch = issuedEpoch;
  void promise.then(
    () => { if (sharedReadPromise === promise) sharedReadPromise = null; },
    () => { if (sharedReadPromise === promise) sharedReadPromise = null; },
  );
  return { promise, token, issuedSerial, issuedEpoch };
}

/** 有界校准（base 未知时调用）：只复用**同一应用代次**内发起的在途读取；
    否则/仍未知则强制新鲜读取（至多两轮）。成功置 base 返回 true；失败/持续被
    更新读取取代返回 false（调用方不发送本笔，可见失败、不改库）。 */
async function calibrateBase(): Promise<boolean> {
  if (appSettingsBaseKnown) return true;
  for (let i = 0; i < 2; i += 1) {
    let read = readRawShared(false);
    if (i > 0 || read.issuedEpoch !== appSettingsAppliedEpoch) {
      read = readRawShared(true); // 跨应用代次的在途读取不得当新鲜
    }
    let raw: Record<string, unknown> | null;
    try {
      raw = await read.promise;
    } catch {
      return false;
    }
    if (appSettingsBaseKnown) return true; // 更晚读取已置基线
    if (appSettingsReadSerial === read.token) {
      try {
        acceptBase(raw, { applyViewFilters: false });
      } catch {
        return false; // 响应损坏：不发送（可见失败由调用方呈现）
      }
      return true;
    }
  }
  return false;
}
/** 待写意图（发起序）：乐观 UI 投影与失败回投的唯一事实来源。 */
interface SettingsWriteIntent {
  seq: number;
  patch: Record<string, unknown>;
  /** 乐观落地前的本值（仅显示回退用；载荷生成绝不使用——R5 反例一根因）。 */
  prev: Record<string, unknown>;
}
let pendingIntents: SettingsWriteIntent[] = [];

/** 显式登记读取到的 app_settings 原文（测试/外部接受路径）。
    仅当「确认基线之后没有发起过任何本地写」时接受——不能让迟到的旧原文
    回退已被更新写推进的确认态；读取路径走带凭据的 accept/校准。 */
export function noteConfirmedAppSettings(raw: Record<string, unknown> | null): void {
  if (appSettingsWriteSerial !== confirmedAtWriteSerial) return;
  confirmedAppSettings = raw ? { ...raw } : null;
  appSettingsBaseKnown = true;
  confirmedAtWriteSerial = appSettingsWriteSerial;
}

export interface BootstrapSettingsReadCred {
  token: number;
  startSerial: number;
  startSentInFlight: number;
  startEpoch: number;
}

/** 捕获一次 `app_bootstrap` 发起前的设置读取凭据（与 `bootstrapSettings` 共享读序号与代次）。 */
export async function beginBootstrapSettingsRead(): Promise<BootstrapSettingsReadCred> {
  await appSettingsQueue.awaitFrontier();
  return {
    token: ++appSettingsReadSerial,
    startSerial: appSettingsWriteSerial,
    startSentInFlight: appSettingsSentInFlight,
    startEpoch: appSettingsAppliedEpoch,
  };
}

/** 启动一次 `app_bootstrap` 得到的设置快照直接成为确认基线，不再重复调用 `get_app_settings`。 */
export async function acceptBootstrapSettings(
  raw: Record<string, unknown> | null,
  cred: BootstrapSettingsReadCred,
): Promise<void> {
  const fresh = appSettingsWriteSerial === cred.startSerial
    && cred.startSentInFlight === 0
    && appSettingsReadSerial === cred.token
    && appSettingsAppliedEpoch === cred.startEpoch;
  if (fresh) {
    acceptBase(raw, { applyViewFilters: true });
    return;
  }
  await appSettingsQueue.awaitFrontier();
}

/** 测试专用：清空持久化链/确认基线与待写意图（避免用例间串扰）。 */
export function resetAppSettingsWriteStateForTests(): void {
  appSettingsQueue.reset();
  appSettingsBarrier.reset();
  appSettingsWriteSerial = 0;
  appSettingsSentInFlight = 0;
  appSettingsReadSerial = 0;
  confirmedAppSettings = null;
  appSettingsBaseKnown = false;
  confirmedAtWriteSerial = 0;
  sharedReadPromise = null;
  sharedReadToken = 0;
  sharedReadIssuedSerial = 0;
  sharedReadIssuedEpoch = 0;
  appSettingsAppliedEpoch = 0;
  pendingIntents = [];
}

/** 乐观 UI 投影：当前值叠 base（已知时）+ 按序叠仍有效意图。
    回读/校准/写落定/失败回投都经本函数——同一份「基线+意图」事实，UI 不再由
    某次快照整包覆写。 */
function projectSettings(): void {
  const store = appStore();
  const state = store.getState();
  const schema = state.settingsSchema;
  const next = { ...(state.settings as unknown as Record<string, unknown>) };
  if (appSettingsBaseKnown && confirmedAppSettings) {
    Object.assign(next, sanitizeSettingsPatch(confirmedAppSettings, schema));
  }
  for (const intent of pendingIntents) Object.assign(next, intent.patch);
  store.setState({ settings: normalizeStoredSettings(next, schema) as unknown as SettingsState });
}

/** 接受一份基线对象（启动读取 / 应用回读 / 有界校准共用）：置 base 并投影
    （仍有效意图的键值被保留——窗口内点击/校准期间的点击不丢）。 */
function acceptBase(raw: Record<string, unknown> | null, opts?: { applyViewFilters?: boolean }): void {
  if (raw !== null && !isPlainSettingsObject(raw)) {
    throw new Error('无效的设置快照');
  }
  confirmedAppSettings = raw ? { ...raw } : null;
  appSettingsBaseKnown = true;
  confirmedAtWriteSerial = appSettingsWriteSerial;
  projectSettings();
  if (opts?.applyViewFilters && raw) {
    const store = appStore();
    const schema = store.getState().settingsSchema;
    const saved = raw as Partial<SettingsState>;
    const view = saved.startupView;
    const validView = typeof view === 'string' && isValidSetting('startupView', view, schema);
    store.setState((s) => ({
      activeViewFilter: validView ? (view as ViewFilterType) : s.activeViewFilter,
      timelineFilter: typeof saved.hideReadOnStartup === 'boolean'
        ? (saved.hideReadOnStartup ? 'unread' : 'all')
        : s.timelineFilter,
    }));
  }
}

/** 意图出队（不碰 UI）。 */
function removeIntent(intent: SettingsWriteIntent): void {
  pendingIntents = pendingIntents.filter((i) => i !== intent);
}

/** 失败/未发送意图的显示回投：该笔键回到 base 值（无 base 键时回 prev）；更晚
    未落定意图触及的键**不直接改 UI**，但把稳定底值下传给它们（其 prev 重写为
    该底值）——更晚意图再失败时回投到底值，而不是"失败笔乐观后的中间值"
    （R6：空/partial 基线下的同键连续失败不得经后笔 prev 残留）。随后整体投影。 */
function revertIntent(intent: SettingsWriteIntent): void {
  const store = appStore();
  const state = store.getState();
  const later = pendingIntents.filter((i) => i !== intent && i.seq > intent.seq);
  const laterKeys = new Set(later.flatMap((i) => Object.keys(i.patch)));
  const baseObj = appSettingsBaseKnown && confirmedAppSettings
    ? (sanitizeSettingsPatch(confirmedAppSettings, state.settingsSchema) as Record<string, unknown>)
    : null;
  const next = { ...(state.settings as unknown as Record<string, unknown>) };
  for (const k of Object.keys(intent.patch)) {
    const floor = baseObj && k in baseObj ? baseObj[k] : intent.prev[k];
    if (laterKeys.has(k)) {
      for (const w of later) {
        if (k in w.patch) w.prev[k] = floor; // 稳定底值下传（覆盖中间乐观值）
      }
      continue;
    }
    next[k] = floor;
  }
  removeIntent(intent);
  store.setState({ settings: next as unknown as SettingsState });
  projectSettings();
}

/** 上传等「读取已保存配置」前的前沿等待：只等**捕获时**的写链尾（发起前已
    在途/排队的设置写真都落定），不设门——网络往返不阻塞之后任何设置操作。 */
export async function awaitAppSettingsWriteFrontier(): Promise<void> {
  await appSettingsQueue.awaitFrontier();
}

/** 配置应用写边界（用户确认后调用）：同步捕获「前一边界 + 当时的写链尾」并
    发布 own gate——此后发出的 updateSettings 请求排在应用之后（乐观落地不受
    影响），每笔仅发送显式 patch，后端事务合并并返回完整基线。成功/失败都在 finally 释放
    自己的门；清门只在自己仍是尾时发生（后发边界的门不被旧边界打开）。 */
export function runAppSettingsApplyBoundary<T>(fn: () => Promise<T>): Promise<T> {
  return appSettingsBarrier.runBarrier(fn);
}

/** 配置应用后的 app_settings 真实回读（应用边界内调用）：后端应用已提交，
    读取结果成为新基线；**强制新鲜读取**（不复用应用前在途的读取，并推进应用
    代次使更早的共享读取对后续等待者失效）；窗口内点击由投影保留。读取同样
    占用读取凭据（后发起者优先）。 */
export async function readBackAppliedAppSettings(opts: { applyViewFilters?: boolean } = {}): Promise<void> {
  appSettingsAppliedEpoch += 1; // 应用代次推进：更早发起的在途读取不得被 join 为新鲜
  const read = readRawShared(true);
  const raw = await read.promise;
  if (appSettingsReadSerial !== read.token) return; // 更晚的读取已发起：本读取过期
  acceptBase(raw, { applyViewFilters: opts.applyViewFilters !== false });
}

/** 应用已提交但设置回读失败：基线未知（不假称可恢复）——此后每笔写发送前
    必须校准；校准失败则不发送（不以旧全量覆盖未读回的远端键）。同时推进应用
    代次：更早发起的在途读取不得对后续等待者冒充新鲜。 */
export function markAppSettingsUnconfirmed(): void {
  confirmedAppSettings = null;
  appSettingsBaseKnown = false;
  confirmedAtWriteSerial = appSettingsWriteSerial;
  appSettingsAppliedEpoch += 1;
}

/** 整库替换才回到默认设置；普通同步只叠真实设置，按 settingsSchema 的 device 作用域保留机器选项。 */
export function resetAppSettingsForLibraryRestore(): void {
  const state = appStore().getState();
  const schema = state.settingsSchema;
  const defaults = getDefaultSettingsFromSchema(schema);
  const preserved: Record<string, unknown> = { ...(defaults as unknown as Record<string, unknown>) };
  const current = state.settings as unknown as Record<string, unknown>;
  for (const key of getDeviceSettingKeys(schema)) {
    preserved[key] = current[key];
  }
  markAppSettingsUnconfirmed();
  appStore().setState({ settings: preserved as unknown as SettingsState });
}

export const createSettingsSlice: StateCreator<AppState, [], [], SettingsSlice> = (set, get) => ({
  settings: { ...DEFAULT_APP_SETTINGS },

  updateSettings: (partial) => {
    const accepted = sanitizeSettingsPatch(partial as Record<string, unknown>, get().settingsSchema);
    /* 全部非法 → 纯 no-op：不 set（不产生无意义的重渲染），也不发落库 IPC */
    if (Object.keys(accepted).length === 0) return;
    const gateAtIssue = appSettingsBarrier.captureGate();
    const prev: Record<string, unknown> = {};
    {
      const cur = get().settings as unknown as Record<string, unknown>;
      for (const k of Object.keys(accepted)) prev[k] = cur[k];
    }
    /* 乐观应用到内存（保留既有交互手感）；持久化按下方串行链落库。 */
    set((s) => ({ settings: { ...s.settings, ...accepted } }));
    if (!isTauri()) return;
    /* R5：意图登记（patch = 本笔已校验键值；prev 仅显示回退用）。每笔发送时只携带自己的显式 patch，不携带任何其它笔意图。 */
    const serial = ++appSettingsWriteSerial;
    const intent: SettingsWriteIntent = { seq: serial, patch: accepted as Record<string, unknown>, prev };
    pendingIntents.push(intent);
    void appSettingsQueue.enqueue(async () => {
      if (gateAtIssue) {
        await gateAtIssue;
      }
      if (!appSettingsBaseKnown && !(await calibrateBase())) {
        revertIntent(intent);
        get().showToast('设置未保存：配置基线未确认（应用回读失败），请稍后重试');
        return;
      }
      let committed: Record<string, unknown>;
      try {
        appSettingsSentInFlight += 1;
        try {
          const rawCommitted = await api.patchAppSettings(intent.patch);
          if (!isPlainSettingsObject(rawCommitted)) throw new Error('无效的设置快照');
          committed = rawCommitted;
        } finally {
          appSettingsSentInFlight = Math.max(0, appSettingsSentInFlight - 1);
        }
      } catch (e: unknown) {
        revertIntent(intent);
        get().showToast(`设置保存失败：${extractError(e)}`);
        return;
      }
      removeIntent(intent);
      confirmedAppSettings = { ...committed };
      appSettingsBaseKnown = true;
      confirmedAtWriteSerial = serial;
      projectSettings();
    });
  },

  bootstrapSettings: async () => {
    if (!isTauri()) return;
    await appSettingsQueue.awaitFrontier();
    const startSerial = appSettingsWriteSerial;
    const startSentInFlight = appSettingsSentInFlight;
    const startEpoch = appSettingsAppliedEpoch;
    let read = readRawShared();
    if (read.issuedSerial !== startSerial || read.issuedEpoch !== startEpoch) {
      read = readRawShared(true);
    }
    try {
      const raw = await read.promise;
      const fresh = appSettingsWriteSerial === startSerial
        && startSentInFlight === 0
        && appSettingsReadSerial === read.token
        && read.issuedSerial === startSerial
        && read.issuedEpoch === startEpoch;
      if (fresh) {
        acceptBase(raw, { applyViewFilters: true });
        return;
      }
      await appSettingsQueue.awaitFrontier();
    } catch (e) {
      console.error('restore settings failed:', e);
    }
  },
});
