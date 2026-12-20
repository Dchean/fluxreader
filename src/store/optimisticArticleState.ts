import type { StoreApi } from 'zustand';
import { api, extractError } from '../lib/api';
import type { ArticleEntry, ContentLayoutType } from '../types';
import {
  getBodyEntry,
  invalidateContentRevision,
  reconcileBodyEntities,
  reconcileFulltextLocation,
} from './bodyCache';
import type { BodyRowFact } from './bodyCache';
import { appStore } from './storeRef';
import type { AppState, ScopeCountsSnapshot } from './types';
import { registerViewCacheMutateHook, syncCurrentViewCache, viewEntriesCache } from './viewCache';

/* ============================================================
   乐观读/藏版本守卫、快照合并、计数有序对账与历史回收单点。
   ============================================================ */

let boundStore: StoreApi<AppState> | undefined;
let releaseFlagHistorySubscription: (() => void) | undefined;

/** 绑定 store 变更与视图缓存变动监听以回收离屏字段历史（由 store.ts 装配调用）。 */
export function bindFlagHistoryPruner(storeApi: StoreApi<AppState>): void {
  releaseFlagHistorySubscription?.();
  boundStore = storeApi;
  registerViewCacheMutateHook(scheduleFlagHistoryPrune);
  releaseFlagHistorySubscription = storeApi.subscribe((state, previous) => {
    if (state.readingSession !== previous.readingSession || state.entries !== previous.entries) {
      scheduleFlagHistoryPrune();
    }
  });
}

/** 快照整体替换唯一共用实现：保护流式 AI 产物、在途/较新读藏意图，并对后端行执行正文修订与 AI 缓存对齐。 */
export function mergeSnapshotEntries(
  prevEntries: ArticleEntry[],
  nextEntries: ArticleEntry[],
  fromBackend: boolean,
  rowsFetchedAt: number,
  opts?: { writtenAfterSerial?: number; inFlightAtStart?: ReadonlySet<string> | null },
): { entries: ArticleEntry[] } {
  const writtenAfter = fromBackend ? opts?.writtenAfterSerial : undefined;
  const inFlightAtStart = fromBackend ? opts?.inFlightAtStart ?? null : null;
  const isProtectedField = (id: string, field: 'isRead' | 'isStarred'): boolean => {
    if (!fromBackend) return false;
    if (writtenAfter !== undefined && entryFieldWrittenAfter(id, field, writtenAfter)) return true;
    return inFlightAtStart !== null && inFlightAtStart.has(entryVersionKey(id, field));
  };
  const prevById = new Map(prevEntries.map((a) => [a.id, a] as const));
  const generatingIds = appStore().getState().summarizingIds;
  const translatingIds = appStore().getState().translatingIds;
  const entries = nextEntries.map((a) => {
    const prev = prevById.get(a.id);
    let merged = a;
    const generating = !!(generatingIds[a.id] || translatingIds[a.id]);
    if (prev && generating && (prev.aiSummary || prev.translatedContent)) {
      merged = {
        ...merged,
        aiSummary: merged.aiSummary || prev.aiSummary,
        translatedContent: merged.translatedContent || prev.translatedContent,
        aiSummarySig: merged.aiSummary ? merged.aiSummarySig : prev.aiSummarySig,
        translatedSig: merged.translatedContent ? merged.translatedSig : prev.translatedSig,
        translationDraftOwner: merged.translatedContent ? merged.translationDraftOwner : prev.translationDraftOwner,
      };
    } else if (prev?.url && !a.url) {
      merged = { ...merged, url: prev.url };
    }
    for (const field of ['isRead', 'isStarred'] as const) {
      const key = entryVersionKey(a.id, field);
      const chain = flagWrites.get(key);
      if (chain) {
        if (chain.baseline === undefined) chain.baseline = a[field];
        chain.projected ??= { feedId: a.feedId, value: chain.baseline };
      }
      if (isProtectedField(a.id, field)) {
        const value = entryFieldValues.get(key)?.value ?? prev?.[field];
        if (value !== undefined) merged = { ...merged, [field]: value };
      }
    }
    return merged;
  });
  if (fromBackend) {
    for (const a of entries) {
      const prevRow = prevById.get(a.id);
      const snapshotChanged =
        !prevRow
        || prevRow.contentId !== a.contentId
        || (prevRow.contentRevision ?? 0) !== (a.contentRevision ?? 0);
      const rec = getBodyEntry(a.id);
      const anchorMismatch =
        rec != null
        && rec.contentId !== null
        && rec.entryAnchor !== null
        && rec.entryAnchor !== `${a.feedId}|${a.title}`;
      if (snapshotChanged || anchorMismatch) {
        invalidateContentRevision(
          a.id,
          a.contentId ?? null,
          a.contentRevision ?? 0,
          `${a.feedId}|${a.title}`,
        );
      }
    }
    const facts = new Map<string, BodyRowFact>();
    const prevSnippets = new Map<string, string>();
    const nextById = new Map(nextEntries.map((a) => [a.id, a] as const));
    for (const a of entries) {
      const src = nextById.get(a.id);
      if (src) {
        reconcileFulltextLocation(a.id, {
          url: src.urlKnown ? src.url ?? null : undefined,
          anchor: `${src.feedId}|${src.title}`,
          unavailable: src.unavailable,
        });
      }
      if (!isProtectedField(a.id, 'isRead') || (src !== undefined && src.isRead === a.isRead)) {
        bumpEntryVersion(a.id, 'isRead');
      }
      if (!isProtectedField(a.id, 'isStarred') || (src !== undefined && src.isStarred === a.isStarred)) {
        bumpEntryVersion(a.id, 'isStarred');
      }
      for (const field of ['isRead', 'isStarred'] as const) {
        const value = entryFieldValues.get(entryVersionKey(a.id, field));
        if (value && !isProtectedField(a.id, field)) value.value = a[field];
      }
      facts.set(a.id, {
        aiSummary: a.aiSummary,
        translatedContent: a.translatedContent,
        aiSummarySig: a.aiSummarySig ?? null,
        translatedSig: a.translatedSig ?? null,
        snippet: a.snippet,
      });
    }
    for (const p of prevEntries) prevSnippets.set(p.id, p.snippet);
    reconcileBodyEntities(facts, rowsFetchedAt, (id) => !!(generatingIds[id] || translatingIds[id]), prevSnippets);
  }
  return { entries };
}

/* ---- 字段级版本号、写入序号、在途前沿与有界回收 ---- */

const entryMutationVersion = new Map<string, number>();
const entryVersionKey = (id: string, field: 'isRead' | 'isStarred'): string => `${id}|${field}`;

/** 读条目当前字段变更版本（未被写过的条目/字段为 0）。 */
export function getEntryVersion(id: string, field: 'isRead' | 'isStarred'): number {
  return entryMutationVersion.get(entryVersionKey(id, field)) ?? 0;
}

function bumpEntryVersion(id: string, field: 'isRead' | 'isStarred'): void {
  const key = entryVersionKey(id, field);
  entryMutationVersion.set(key, (entryMutationVersion.get(key) ?? 0) + 1);
}

const entryFieldWriteSerial = new Map<string, number>();
const entryFieldValues = new Map<string, { value: boolean | undefined }>();
let entrySnapshotReadId = 0;
const entrySnapshotReadFrontiers = new Map<number, { serial: number; inFlight: ReadonlySet<string> | null }>();
let flagHistoryPruneQueued = false;

function scheduleFlagHistoryPrune(): void {
  if (flagHistoryPruneQueued) return;
  flagHistoryPruneQueued = true;
  queueMicrotask(() => {
    flagHistoryPruneQueued = false;
    pruneFlagHistory();
  });
}

function pruneFlagHistory(): void {
  if (!boundStore) return;
  if (localFlagWritesInFlight > 0) return;
  const state = boundStore.getState();
  const retained = new Set(state.readingSession?.memberIds ?? []);
  for (const row of state.entries) retained.add(row.id);
  for (const snapshot of viewEntriesCache.values()) {
    for (const row of snapshot.entries) retained.add(row.id);
  }
  let oldestRead = Number.POSITIVE_INFINITY;
  const protectedAtReadStart = new Set<string>();
  for (const read of entrySnapshotReadFrontiers.values()) {
    oldestRead = Math.min(oldestRead, read.serial);
    for (const key of read.inFlight ?? []) protectedAtReadStart.add(key);
  }
  for (const key of entryMutationVersion.keys()) {
    const id = key.slice(0, key.lastIndexOf('|'));
    if (
      retained.has(id)
      || entryFieldInFlight.has(key)
      || flagWrites.has(key)
      || protectedAtReadStart.has(key)
      || (entryFieldWriteSerial.get(key) ?? -1) >= oldestRead
    ) {
      continue;
    }
    entryMutationVersion.delete(key);
    entryFieldWriteSerial.delete(key);
    entryFieldValues.delete(key);
  }
}

/** 属性读取持有前沿租约；完成/过时/失败都释放，防止无限保留已离开会话的影子。 */
export function beginEntrySnapshotRead() {
  const id = ++entrySnapshotReadId;
  const writtenAfterSerial = currentLocalFlagWriteSerial();
  const inFlightAtStart = entryInFlightFieldKeys();
  entrySnapshotReadFrontiers.set(id, { serial: writtenAfterSerial, inFlight: inFlightAtStart });
  return {
    rowsFetchedAt: Date.now(),
    writtenAfterSerial,
    inFlightAtStart,
    release: () => {
      if (!entrySnapshotReadFrontiers.delete(id)) return;
      scheduleFlagHistoryPrune();
    },
  };
}

/** 诊断存量，不修改状态；门禁验证离开成员/缓存且无在途后能回收。 */
export function entryFlagHistorySize(): number {
  return entryFieldValues.size;
}

function recordEntryFieldWrite(id: string, field: 'isRead' | 'isStarred'): void {
  entryFieldWriteSerial.set(entryVersionKey(id, field), currentLocalFlagWriteSerial());
}

function entryFieldWrittenAfter(id: string, field: 'isRead' | 'isStarred', baseline: number): boolean {
  return (entryFieldWriteSerial.get(entryVersionKey(id, field)) ?? -1) > baseline;
}

const entryFieldInFlight = new Map<string, number>();

function beginEntryFieldWrite(id: string, field: 'isRead' | 'isStarred'): void {
  const key = entryVersionKey(id, field);
  entryFieldInFlight.set(key, (entryFieldInFlight.get(key) ?? 0) + 1);
}

function endEntryFieldWrite(id: string, field: 'isRead' | 'isStarred'): void {
  const key = entryVersionKey(id, field);
  const n = (entryFieldInFlight.get(key) ?? 0) - 1;
  if (n > 0) entryFieldInFlight.set(key, n);
  else entryFieldInFlight.delete(key);
  scheduleFlagHistoryPrune();
}

/** 读取发起时捕获在途写键集合（空集返回 null）。 */
export function entryInFlightFieldKeys(): Set<string> | null {
  return entryFieldInFlight.size > 0 ? new Set(entryFieldInFlight.keys()) : null;
}

let localFlagWriteSerial = 0;

function bumpLocalFlagWrite(): void {
  localFlagWriteSerial += 1;
}

/** 读当前本地读/藏写入序号（对账发起时快照、落地时比对）。 */
export function currentLocalFlagWriteSerial(): number {
  return localFlagWriteSerial;
}

/* ---- 计数有序对账协议 ---- */

type CountRow = { total: number; unread: number; starred: number; today: number };

let countsFetchSerial = 0;
let localFlagWritesInFlight = 0;
let countsReconcileAfterWrites = false;
let localFlagWriteSettleSerial = 0;

/** 读当前写结算序号（计数读取发起时快照、落地时比对）。 */
export function currentFlagWriteSettleSerial(): number {
  return localFlagWriteSettleSerial;
}

function beginLocalFlagWrite(): void {
  localFlagWritesInFlight += 1;
}

function endLocalFlagWrite(): void {
  localFlagWritesInFlight = Math.max(0, localFlagWritesInFlight - 1);
  localFlagWriteSettleSerial += 1;
  scheduleFlagHistoryPrune();
  if (localFlagWritesInFlight === 0 && countsReconcileAfterWrites) {
    countsReconcileAfterWrites = false;
    scheduleCountsReconcile({ force: true });
  }
}

/** 计数读取发起（reload 与对账共用）：返回本次读取令牌。 */
export function beginCountsFetch(): number {
  countsFetchSerial += 1;
  return countsFetchSerial;
}

/** 计数落地资格：令牌仍是最新 + 无在途未提交意图。 */
export function canLandCounts(token: number): boolean {
  return token === countsFetchSerial && localFlagWritesInFlight === 0;
}

/** 测试与诊断：当前在途本地读/藏写意图数。 */
export function localFlagWritesPending(): number {
  return localFlagWritesInFlight;
}

export function buildScopeCountsSnapshot(
  detail: { all?: unknown; folders?: unknown } | null,
  layout: ContentLayoutType,
): ScopeCountsSnapshot | null {
  if (!detail || typeof detail !== 'object') return null;
  const d = detail as {
    all?: Partial<CountRow>;
    folders?: Array<{ scopeId?: number } & Partial<CountRow>>;
  };
  if (!d.all || typeof d.all.total !== 'number') return null;
  const folders = new Map<string, CountRow>();
  for (const f of d.folders ?? []) {
    if (typeof f.scopeId !== 'number') continue;
    folders.set(`cat-${f.scopeId}`, {
      total: Number(f.total ?? 0),
      unread: Number(f.unread ?? 0),
      starred: Number(f.starred ?? 0),
      today: Number(f.today ?? 0),
    });
  }
  return {
    layout,
    all: {
      total: Number(d.all.total ?? 0),
      unread: Number(d.all.unread ?? 0),
      starred: Number(d.all.starred ?? 0),
      today: Number(d.all.today ?? 0),
    },
    folders,
  };
}

export function feedCountsFromRows(
  rows: Array<{ feedId: number } & Partial<CountRow>> | null,
): Map<string, CountRow> | null {
  if (!rows) return null;
  const next = new Map<string, CountRow>();
  for (const c of rows) {
    next.set(String(c.feedId), {
      total: Number(c.total ?? 0),
      unread: Number(c.unread ?? 0),
      starred: Number(c.starred ?? 0),
      today: Number(c.today ?? 0),
    });
  }
  return next;
}

type CountsReconcileOutcome = 'applied' | 'stale' | 'failed' | 'skipped';

/** 有序计数对账：单次 counts_snapshot 读取 → 通过全部守卫后整体替换 feedCounts 与 scopeCounts。 */
export async function reconcileCountsOrdered(): Promise<CountsReconcileOutcome> {
  const s0 = appStore().getState();
  const layout = s0.activeContentLayout;
  const flagSerial = currentLocalFlagWriteSerial();
  const settleSerial = currentFlagWriteSettleSerial();
  const token = beginCountsFetch();
  let snap: Awaited<ReturnType<typeof api.countsSnapshot>>;
  try {
    snap = await api.countsSnapshot(layout);
  } catch {
    return 'failed';
  }
  if (!snap) return 'skipped';
  const s1 = appStore().getState();
  if (currentLocalFlagWriteSerial() !== flagSerial) return 'stale';
  if (!canLandCounts(token)) return 'stale';
  if (currentFlagWriteSettleSerial() !== settleSerial) {
    scheduleCountsReconcile({ force: true });
    return 'stale';
  }
  const feedCounts = feedCountsFromRows(snap.feeds);
  if (!feedCounts) return 'skipped';
  if (s1.activeContentLayout === layout) {
    appStore().setState({
      feedCounts,
      scopeCounts: buildScopeCountsSnapshot(snap.scope, layout),
    });
  } else {
    appStore().setState({ feedCounts });
  }
  return 'applied';
}

/** 安排有序计数对账（force 时若仍有在途写则等最后一笔结算后补查）。 */
export function scheduleCountsReconcile(opts?: { force?: boolean }): void {
  if (opts?.force && localFlagWritesInFlight > 0) {
    countsReconcileAfterWrites = true;
    return;
  }
  void reconcileCountsOrdered().then((outcome) => {
    if (!opts?.force || outcome !== 'stale') return;
    if (localFlagWritesInFlight > 0) countsReconcileAfterWrites = true;
    else void reconcileCountsOrdered().catch(() => { /* 保留现值，下次正常刷新可恢复 */ });
  }).catch(() => { /* 保守：保留现值 */ });
}

/* ---- 字段投影、回执收敛、乐观写链与统一提交尾链 ---- */

export function applyReadReceipt(
  receipts: ReadonlyArray<{ id: number | string; feedId: number | string }> | null | undefined,
  skipIds?: ReadonlySet<string>,
  flagSerialAtRequest?: number,
): void {
  if (!receipts || receipts.length === 0) return;
  const applied: EntryFlagProjection[] = [];
  for (const r of receipts) {
    const id = String(r.id);
    if (skipIds?.has(id)) continue;
    if (flagSerialAtRequest !== undefined && entryFieldWrittenAfter(id, 'isRead', flagSerialAtRequest)) {
      continue;
    }
    applied.push({ id, field: 'isRead', value: true, fallback: { feedId: String(r.feedId), value: false } });
  }
  projectEntryFlags(applied, { countChanges: false, recordIntent: true });
}

export function flipEntryFlag(id: string, field: 'isRead' | 'isStarred'): void {
  const s = appStore().getState();
  const entry = s.entries.find((e) => e.id === id);
  if (!entry) return;
  projectEntryFlags([{ id, field, value: !entry[field] }]);
}

export function markEntriesRead(ids: Set<string>): void {
  const s = appStore().getState();
  projectEntryFlags(
    s.entries
      .filter((entry) => ids.has(entry.id) && !entry.isRead)
      .map((entry) => ({ id: entry.id, field: 'isRead', value: true })),
  );
}

interface EntryRollbackClaim {
  id: string;
  field: 'isRead' | 'isStarred';
  prev: boolean | undefined;
  version: number;
}

interface RollbackOutcome {
  restored: boolean;
  takenOver: boolean;
}

function rollbackEntryClaims(claims: readonly EntryRollbackClaim[]): RollbackOutcome {
  const known: EntryFlagProjection[] = [];
  let takenOver = false;
  for (const claim of claims) {
    if (claim.prev !== undefined) {
      known.push({ id: claim.id, field: claim.field, value: claim.prev, version: claim.version });
    } else if (getEntryVersion(claim.id, claim.field) === claim.version) {
      entryFieldValues.delete(entryVersionKey(claim.id, claim.field));
    } else {
      takenOver = true;
    }
  }
  const outcome = projectEntryFlags(known, { bumpVersion: false });
  return { ...outcome, takenOver: outcome.takenOver || takenOver };
}

interface EntryFlagProjection {
  id: string;
  field: 'isRead' | 'isStarred';
  value: boolean;
  version?: number;
  fallback?: { feedId: string; value: boolean };
}

function projectEntryFlags(
  projections: readonly EntryFlagProjection[],
  options: { bumpVersion?: boolean; countChanges?: boolean; recordIntent?: boolean } = {},
): RollbackOutcome {
  if (projections.length === 0) return { restored: false, takenOver: false };
  const s = appStore().getState();
  const activeById = new Map(s.entries.map((entry) => [entry.id, entry]));
  const cached = [...viewEntriesCache.entries()];
  const cachedById = new Map<string, ArticleEntry>();
  const cachedSourceConflicts = new Set<string>();
  for (const [, snapshot] of cached) {
    for (const entry of snapshot.entries) {
      const previous = cachedById.get(entry.id);
      if (previous && previous.feedId !== entry.feedId) cachedSourceConflicts.add(entry.id);
      if (!cachedById.has(entry.id)) cachedById.set(entry.id, entry);
    }
  }
  const accepted = new Map<string, EntryFlagProjection>();
  const changedFields: EntryFlagProjection[] = [];
  let feedCounts = s.feedCounts;
  let takenOver = false;
  let needsCounts = false;
  for (const [key, projection] of new Map(projections.map((item) => [entryVersionKey(item.id, item.field), item]))) {
    const version = getEntryVersion(projection.id, projection.field);
    if (projection.version !== undefined && projection.version !== version) {
      takenOver = true;
      continue;
    }
    const active = activeById.get(projection.id);
    const chain = flagWrites.get(key);
    const tracked = chain?.version === version ? chain : undefined;
    const representative = active ?? cachedById.get(projection.id);
    const baseline = active
      ? { value: active[projection.field], feedId: active.feedId }
      : tracked?.projected ?? (representative ? { value: representative[projection.field], feedId: representative.feedId } : projection.fallback);
    const counted = tracked?.projected ?? baseline;
    accepted.set(key, projection);
    if (!active && tracked) needsCounts = true;
    const sourceChanged = cachedSourceConflicts.has(projection.id)
      || (active && tracked?.projected && active.feedId !== tracked.projected.feedId)
      || (representative && projection.fallback && representative.feedId !== projection.fallback.feedId);
    if (sourceChanged) needsCounts = true;
    const previousValue = entryFieldValues.get(key)?.value;
    if (
      options.recordIntent
      || (baseline && baseline.value !== projection.value)
      || (previousValue !== undefined && previousValue !== projection.value)
    ) {
      changedFields.push(projection);
    }
    if (counted && counted.value !== projection.value) {
      if (options.countChanges !== false && !sourceChanged) {
        const counts = feedCounts.get(counted.feedId);
        if (counts) {
          const field = projection.field === 'isRead' ? 'unread' : 'starred';
          const delta = projection.field === 'isRead' ? (projection.value ? -1 : 1) : (projection.value ? 1 : -1);
          if (feedCounts === s.feedCounts) feedCounts = new Map(feedCounts);
          feedCounts.set(counted.feedId, { ...counts, [field]: Math.max(0, counts[field] + delta) });
        } else {
          needsCounts = true;
        }
      }
    }
    if (tracked && baseline) tracked.projected = { feedId: baseline.feedId, value: projection.value };
  }
  const update = (entries: ArticleEntry[]): ArticleEntry[] => {
    let changed = false;
    const next = entries.map((entry) => {
      let projected = entry;
      for (const field of ['isRead', 'isStarred'] as const) {
        const target = accepted.get(entryVersionKey(entry.id, field));
        if (!target || projected[field] === target.value) continue;
        changed = true;
        projected = { ...projected, [field]: target.value };
      }
      return projected;
    });
    return changed ? next : entries;
  };
  const entries = update(s.entries);
  let cachedChanged = false;
  for (const [key, snapshot] of cached) {
    const next = update(snapshot.entries);
    if (next === snapshot.entries) continue;
    cachedChanged = true;
    viewEntriesCache.set(key, { ...snapshot, entries: next });
  }
  if (changedFields.length > 0) {
    bumpLocalFlagWrite();
    for (const { id, field } of changedFields) {
      if (options.bumpVersion !== false) bumpEntryVersion(id, field);
      recordEntryFieldWrite(id, field);
      entryFieldValues.set(entryVersionKey(id, field), { value: accepted.get(entryVersionKey(id, field))?.value });
    }
  }
  if (entries !== s.entries && options.bumpVersion !== false) syncCurrentViewCache(entries);
  if (entries !== s.entries || feedCounts !== s.feedCounts) appStore().setState({ entries, feedCounts });
  if (needsCounts) scheduleCountsReconcile({ force: true });
  scheduleFlagHistoryPrune();
  return { restored: changedFields.length > 0 || cachedChanged, takenOver };
}

type FlagIntent = { value: boolean; pending: boolean; failed: boolean };
interface FlagWriteChain {
  baseline: boolean | undefined;
  version: number;
  intents: FlagIntent[];
  projected?: { feedId: string; value: boolean };
}
const flagWrites = new Map<string, FlagWriteChain>();

function trackEntryFlagWrite(
  claim: EntryRollbackClaim,
  target: boolean,
  countedProjection?: { feedId: string; value: boolean } | null,
): (failed: boolean) => RollbackOutcome {
  const key = entryVersionKey(claim.id, claim.field);
  const existing = flagWrites.get(key);
  const writes: FlagWriteChain = existing?.version === claim.version - 1
    ? existing
    : { baseline: claim.prev, version: claim.version, intents: [] };
  writes.version = claim.version;
  if (countedProjection !== undefined) {
    if (countedProjection) writes.projected = countedProjection;
  } else {
    const entry = appStore().getState().entries.find((row) => row.id === claim.id);
    if (entry) writes.projected = { feedId: entry.feedId, value: target };
  }
  const intent: FlagIntent = { value: target, pending: true, failed: false };
  writes.intents.push(intent);
  flagWrites.set(key, writes);
  return (failed) => {
    if (!intent.pending) return { restored: false, takenOver: false };
    intent.pending = false;
    intent.failed = failed;
    const value = writes.intents.reduce((prev, item) => (item.failed ? prev : item.value), writes.baseline);
    const outcome = writes.intents.some((item) => item.failed)
      ? rollbackEntryClaims([{ ...claim, prev: value, version: writes.version }])
      : { restored: false, takenOver: false };
    if (!writes.intents.some((item) => item.pending) && flagWrites.get(key) === writes) flagWrites.delete(key);
    scheduleFlagHistoryPrune();
    return outcome;
  };
}

function beginFlagWriteFlight(ids: readonly string[], field: EntryRollbackClaim['field']) {
  beginLocalFlagWrite();
  for (const id of ids) beginEntryFieldWrite(id, field);
  const releaseFields = () => {
    for (const id of ids) endEntryFieldWrite(id, field);
  };
  return (settlements: readonly ReturnType<typeof trackEntryFlagWrite>[], confirmCaptured?: () => void) => {
    const serial = currentLocalFlagWriteSerial();
    let finished = false;
    return {
      serial,
      finish(failed: boolean) {
        if (finished) return { takenOver: false };
        finished = true;
        if (!confirmCaptured) {
          endLocalFlagWrite();
          releaseFields();
        }
        try {
          let takenOver = false;
          for (const settle of settlements) {
            if (settle(failed).takenOver) takenOver = true;
          }
          if (!failed) confirmCaptured?.();
          return { takenOver };
        } finally {
          if (confirmCaptured) {
            releaseFields();
            endLocalFlagWrite();
          }
        }
      },
    };
  };
}

function beginProjectedFlagWrite(ids: readonly string[], field: EntryRollbackClaim['field'], prev: boolean) {
  const settlements = ids.map((id) => trackEntryFlagWrite({ id, field, prev, version: getEntryVersion(id, field) }, !prev));
  const bindSettlement = beginFlagWriteFlight(ids, field);
  return bindSettlement(settlements);
}

/** 捕获成员全读：已驻留和未驻留共用同一字段声明与前沿。 */
export function beginCapturedReadWrite(memberIds: readonly string[]) {
  const s = appStore().getState();
  const known = new Map<string, ArticleEntry>();
  for (const snapshot of viewEntriesCache.values()) {
    for (const row of snapshot.entries) known.set(row.id, row);
  }
  for (const row of s.entries) known.set(row.id, row);
  const ids = [...new Set(memberIds)];
  const previous = new Map(ids.map((id) => [id, known.get(id)?.isRead ?? entryFieldValues.get(entryVersionKey(id, 'isRead'))?.value]));
  const bindSettlement = beginFlagWriteFlight(ids, 'isRead');
  projectEntryFlags(ids.map((id) => ({ id, field: 'isRead', value: true })), { recordIntent: true });
  const claims = ids.map((id): EntryRollbackClaim => ({ id, field: 'isRead', prev: previous.get(id), version: getEntryVersion(id, 'isRead') }));
  const settlements = claims.map((claim) => {
    const row = known.get(claim.id);
    return trackEntryFlagWrite(claim, true, row ? { feedId: row.feedId, value: true } : null);
  });
  return bindSettlement(settlements, () => {
    projectEntryFlags(
      claims.map((claim) => ({ id: claim.id, field: 'isRead', value: true, version: claim.version })),
      { countChanges: false },
    );
  });
}

/** 已完成乐观投影后的统一提交尾链（单条切换 / 打开标读 / 批量标读共用）。 */
export function commitProjectedFlagWrite(opts: {
  ids: readonly string[];
  field: 'isRead' | 'isStarred';
  prev: boolean;
  request: () => Promise<unknown>;
  failureText: (msg: string) => string;
  applyReceipt?: boolean;
  onSuccess?: () => void;
}): void {
  const intent = beginProjectedFlagWrite(opts.ids, opts.field, opts.prev);
  const skipIds = opts.applyReceipt ? new Set(opts.ids) : undefined;
  void opts.request().then((receipt) => {
    intent.finish(false);
    if (opts.applyReceipt) {
      applyReadReceipt(asReadReceipts(receipt), skipIds, intent.serial);
    }
    opts.onSuccess?.();
    scheduleCountsReconcile();
  }).catch((e: unknown) => {
    const outcome = intent.finish(true);
    scheduleCountsReconcile(outcome.takenOver ? { force: true } : undefined);
    appStore().getState().showToast(opts.failureText(extractError(e)));
  });
}

export function optimisticEntryFlagToggle(
  id: string,
  field: 'isRead' | 'isStarred',
  request: (next: boolean) => Promise<unknown>,
  failureText: (msg: string) => string,
  onSuccess?: (next: boolean) => void,
): void {
  const s = appStore().getState();
  const entry = s.entries.find((e) => e.id === id);
  if (!entry) return;
  const prev = entry[field];
  const optimistic = !prev;
  flipEntryFlag(id, field);
  commitProjectedFlagWrite({
    ids: [id],
    field,
    prev,
    request: () => request(optimistic),
    failureText,
    applyReceipt: field === 'isRead' && optimistic,
    onSuccess: onSuccess ? () => onSuccess(optimistic) : undefined,
  });
}

/** 命令返回值 → 回执行（mock 返回 null/非数组 → 无回执）。 */
export function asReadReceipts(
  value: unknown,
): Array<{ id: number | string; feedId: number | string }> | null {
  if (!Array.isArray(value)) return null;
  return value.filter(
    (r): r is { id: number | string; feedId: number | string } =>
      !!r && typeof r === 'object' && 'id' in r && 'feedId' in r,
  );
}
