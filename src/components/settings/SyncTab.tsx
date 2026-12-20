import { useCallback, useEffect, useRef, useState } from 'react';
import { useAppStore } from '../../store';
import {
  api,
  extractError,
  extractErrorCode,
  type PendingConnection,
  type SyncQueueStats,
  type SyncStatusInfo,
} from '../../lib/api';
import { syncStateSummary, subscriptionWriteSummary } from '../../lib/syncPill';
import { ConfirmDialog, SettingRow } from '../../ui';
import { endpointHint } from './endpointHint';
import { syncFailureMessage } from '../../store/syncErrors';
import {
  manualSyncStageName,
  syncActivityLabel,
  SYNC_UNRESPONSIVE_AFTER_MS,
} from '../../store/slices/sync';
import { SyncStatusCards } from './SyncStatusCards';
import { SyncConnectionForm } from './SyncConnectionForm';
import styles from '../Settings.module.css';

/* ---------- TAB 4: 同步 ---------- */

type SaveAndSyncDraft = {
  id: number;
  revision: number;
  protocol: 'greader' | 'fever';
  endpoint: string;
  username: string;
  password: string;
  connected: boolean;
  activateVersion?: number;
};

let saveAndSyncDraftSeq = 0;
let latestCommittedDraftId = 0;

function syncStatusIdentityKey(st: SyncStatusInfo): string {
  const connected = st.connected === true;
  const protocol =
    st.protocol === 'fever' || st.protocol === 'greader' ? st.protocol : '';
  return [
    connected ? '1' : '0',
    connected ? (st.account?.trim() ?? '') : '',
    connected ? protocol : '',
    connected ? (st.endpoint?.trim() ?? '') : '',
  ].join('|');
}

function nextSaveAndSyncDraftId(): number {
  saveAndSyncDraftSeq += 1;
  return saveAndSyncDraftSeq;
}

function normalizedSyncRoot(endpoint: string): string {
  const trimmed = endpoint.trim().replace(/\/+$/, '');
  try {
    const url = new URL(trimmed);
    const port = url.port || (url.protocol === 'http:' ? '80' : url.protocol === 'https:' ? '443' : '');
    return `${url.protocol}//${url.hostname.toLowerCase()}${port ? `:${port}` : ''}${url.pathname.replace(/\/+$/, '')}`;
  } catch {
    return trimmed.toLowerCase();
  }
}

function saveStageKey(draft: SaveAndSyncDraft): string {
  return `sync:save-and-sync:${draft.id}:save`;
}

function syncStageKey(draft: SaveAndSyncDraft): string {
  return `sync:save-and-sync:${draft.id}:sync`;
}

function isSupersededDraft(draft: SaveAndSyncDraft): boolean {
  return draft.id < latestCommittedDraftId;
}

function markDraftCommitted(draft: SaveAndSyncDraft): void {
  latestCommittedDraftId = Math.max(latestCommittedDraftId, draft.id);
}

export function SyncTab() {
  const showToast = useAppStore((s) => s.showToast);
  const dataMode = useAppStore((s) => s.dataMode);
  const settingsOpen = useAppStore((s) => s.settingsOpen);
  const syncStatus = useAppStore((s) => s.syncStatus);
  const backgroundSyncing = useAppStore((s) => s.backgroundSyncing);
  const syncActivityOwner = useAppStore((s) => s.syncActivityOwner);
  const syncActivityToken = useAppStore((s) => s.syncActivityToken);
  const syncStage = useAppStore((s) => s.syncStage);
  const syncStartedAt = useAppStore((s) => s.syncStartedAt);
  const syncRemoteWriteConfirmed = useAppStore((s) => s.syncRemoteWriteConfirmed);
  const syncFailure = useAppStore((s) => s.syncFailure);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const syncAccount = useAppStore((s) => s.syncAccount);
  const syncProtocol = useAppStore((s) => s.syncProtocol);
  const syncEndpoint = useAppStore((s) => s.syncEndpoint);
  const syncLastSync = useAppStore((s) => s.syncLastSync);
  const syncWaiting = useAppStore((s) => s.syncWaiting);
  const syncTerminalFailed = useAppStore((s) => s.syncTerminalFailed);
  const syncBindableRetry = useAppStore((s) => s.syncBindableRetry);
  const syncRetryWait = useAppStore((s) => s.syncRetryWait);
  const syncExpiredUnconfirmed = useAppStore((s) => s.syncExpiredUnconfirmed);
  const syncQueueLastError = useAppStore((s) => s.syncQueueLastError);
  const refreshSyncStatus = useAppStore((s) => s.refreshSyncStatus);
  const refreshSyncQueueStats = useAppStore((s) => s.refreshSyncQueueStats);
  const reloadFromBackend = useAppStore((s) => s.reloadFromBackend);
  const settings = useAppStore((s) => s.settings);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const subOutboxStats = useAppStore((s) => s.subOutboxStats);
  const caps = useAppStore((s) => s.subscriptionCapabilities);
  const saveAndSyncBusyOwner = useAppStore((s) => s.saveAndSyncBusyOwner);
  const beginSaveAndSync = useAppStore((s) => s.beginSaveAndSync);
  const endSaveAndSync = useAppStore((s) => s.endSaveAndSync);

  const [endpoint, setEndpoint] = useState('');
  const [protocol, setProtocol] = useState<'greader' | 'fever'>('greader');
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [syncClock, setSyncClock] = useState(() => Date.now());
  const [testing, setTesting] = useState(false);
  const [disconnecting, setDisconnecting] = useState(false);
  const [retryingExpired, setRetryingExpired] = useState(false);
  const retryExpiredBusyRef = useRef(false);
  const [expiredSnapshotEntry, setExpiredSnapshotEntry] = useState<{
    key: string;
    stats: SyncQueueStats | null;
  } | null>(null);
  const [pendingIdentitySave, setPendingIdentitySave] = useState<SaveAndSyncDraft | null>(null);
  const saving = saveAndSyncBusyOwner !== null || disconnecting;
  const [confirmDisconnect, setConfirmDisconnect] = useState(false);
  const [showWritebackDetails, setShowWritebackDetails] = useState(false);
  const [showActionHelp, setShowActionHelp] = useState(false);
  const [pendingLocalSync, setPendingLocalSync] = useState(0);
  const [syncingLocal, setSyncingLocal] = useState(false);
  const [pendingConn, setPendingConn] = useState<PendingConnection | null>(null);
  const [activateVersion, setActivateVersion] = useState<number | undefined>(undefined);
  const formRevisionRef = useRef(0);
  const formDirtyRef = useRef(false);
  const formStatusSeqRef = useRef(0);
  const formAppliedIdentityRef = useRef('');
  const settingsWasOpenRef = useRef(false);

  useEffect(() => {
    if (syncStatus !== 'syncing' || syncStartedAt == null) return;
    const timer = setInterval(() => setSyncClock(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [syncStatus, syncStartedAt]);

  const touchForm = () => {
    formRevisionRef.current += 1;
  };

  const markFormEdited = () => {
    formDirtyRef.current = true;
    touchForm();
  };

  const applyStatusToForm = useCallback((st: SyncStatusInfo) => {
    touchForm();
    setEndpoint(st.connected ? (st.endpoint ?? '') : '');
    setUsername(st.connected ? (st.account ?? '') : '');
    setPassword('');
    setProtocol(st.protocol === 'fever' ? 'fever' : 'greader');
    formDirtyRef.current = false;
    formAppliedIdentityRef.current = syncStatusIdentityKey(st);
  }, []);

  const refreshFormFromStatus = useCallback(() => {
    const seq = ++formStatusSeqRef.current;
    void refreshSyncStatus((st) => {
      formAppliedIdentityRef.current = syncStatusIdentityKey(st);
    }).then((st) => {
      if (!st || seq !== formStatusSeqRef.current) return;
      if (formDirtyRef.current) {
        formAppliedIdentityRef.current = syncStatusIdentityKey(st);
        return;
      }
      applyStatusToForm(st);
    }).catch(() => {});
  }, [applyStatusToForm, refreshSyncStatus]);

  const ownsDraft = (draft: SaveAndSyncDraft) => formRevisionRef.current === draft.revision;

  const showSupersededDraft = () => {
    showToast('保存草稿已失效：已有更新的连接配置提交');
  };

  useEffect(() => {
    if (dataMode !== 'tauri') return;
    refreshFormFromStatus();
    void api.syncPendingConnection().then((p) => setPendingConn(p)).catch(() => {});
    void refreshSyncQueueStats();
    void useAppStore.getState().refreshSubscriptionOutboxStats();
    void useAppStore.getState().loadSubscriptionCapabilities();
  }, [dataMode, refreshFormFromStatus, refreshSyncQueueStats]);

  const syncIdentityKey = [
    syncConnected ? '1' : '0',
    syncAccount ?? '',
    syncProtocol ?? '',
    syncEndpoint ?? '',
  ].join('|');
  const syncIdentityRef = useRef(syncIdentityKey);
  syncIdentityRef.current = syncIdentityKey;

  const expiredSnapshotKey = `${dataMode}|${syncConnected ? '1' : '0'}|${syncIdentityKey}|${syncExpiredUnconfirmed}`;
  const expiredQueueSnapshot =
    expiredSnapshotEntry?.key === expiredSnapshotKey ? expiredSnapshotEntry.stats : null;

  useEffect(() => {
    if (dataMode !== 'tauri' || !syncConnected) return;
    let active = true;
    const key = expiredSnapshotKey;
    void api.syncQueueStats().then((stats) => {
      if (active) setExpiredSnapshotEntry({ key, stats });
    }).catch(() => {});
    return () => { active = false; };
  }, [dataMode, syncConnected, expiredSnapshotKey]);

  useEffect(() => {
    if (dataMode !== 'tauri') {
      settingsWasOpenRef.current = false;
      return;
    }
    const wasOpen = settingsWasOpenRef.current;
    settingsWasOpenRef.current = settingsOpen;
    if (!settingsOpen) return;
    if (!wasOpen || syncIdentityKey !== formAppliedIdentityRef.current) {
      refreshFormFromStatus();
    }
  }, [dataMode, refreshFormFromStatus, settingsOpen, syncIdentityKey]);

  const doTest = async () => {
    if (!endpoint.trim() || !username.trim() || !password.trim()) {
      showToast('请填写 Endpoint、用户名和密码');
      return;
    }
    setTesting(true);
    try {
      const msg = await api.syncTest(protocol, endpoint.trim(), username.trim(), password.trim());
      showToast(msg ?? '连接成功');
    } catch (e) {
      showToast(`连接失败：${endpointHint(extractError(e))}`);
    } finally {
      setTesting(false);
    }
  };

  async function runPostSaveSync(draft: SaveAndSyncDraft, manageSaving = true): Promise<void> {
    if (isSupersededDraft(draft)) {
      showSupersededDraft();
      return;
    }
    if (manageSaving && !beginSaveAndSync(draft.id)) {
      showToast('已有同步操作进行中，请稍候', {
        label: '重试',
        key: syncStageKey(draft),
        run: () => { void runPostSaveSync(draft); },
      });
      return;
    }
    const syncToken = useAppStore.getState().beginSyncActivity('save-and-sync');
    try {
      const failures: string[] = [];
      let failureStage: 'feeds' | 'states' = 'states';
      let removedFeeds = 0;
      let refreshError: string | null = null;
      let stage: 'feeds' | 'states' | 'refresh' | 'reload' = 'feeds';
      useAppStore.getState().updateSyncActivity(syncToken, { stage });
      try {
        const result = await api.syncRun();
        if (!result) throw new Error('同步服务未返回本轮结果');
        if (result.error) {
          stage = result.error.stage;
          throw result.error;
        }
        if (!result.feeds || !result.states) throw new Error('同步服务未返回完整阶段结果');
        for (const current of ['feeds', 'states'] as const) {
          const report = result[current];
          const failure = syncFailureMessage(report);
          if (failure) {
            if (failures.length === 0) failureStage = current;
            failures.push(failure);
          }
          removedFeeds += report?.removedFeeds ?? 0;
        }
        stage = 'reload';
        useAppStore.getState().updateSyncActivity(syncToken, { stage });
        await reloadFromBackend();
        stage = 'refresh';
        useAppStore.getState().updateSyncActivity(syncToken, { stage });
        try {
          await api.refreshAllFeeds();
        } catch (e) {
          refreshError = extractError(e).trim() || '内容抓取失败（原因未提供）';
        }
        stage = 'reload';
        useAppStore.getState().updateSyncActivity(syncToken, { stage });
        await reloadFromBackend();
        if (refreshError !== null) {
          useAppStore.getState().finishSyncActivity(syncToken, 'error', {
            stage: 'refresh',
            message: refreshError,
          });
          showToast(`后台同步失败：${refreshError}`, {
            label: '重试',
            key: syncStageKey(draft),
            run: () => { void runPostSaveSync(draft); },
          });
          return;
        }
      } catch (e) {
        useAppStore.getState().finishSyncActivity(syncToken, 'error', {
          stage,
          message: extractError(e),
        });
        showToast(`后台同步失败：${extractError(e)}`, {
          label: '重试',
          key: syncStageKey(draft),
          run: () => { void runPostSaveSync(draft); },
        });
        return;
      }
      if (failures.length > 0) {
        useAppStore.getState().finishSyncActivity(syncToken, 'error', {
          stage: failureStage,
          message: failures.join('；'),
        });
        showToast(failures.join('；'), {
          label: '重试',
          key: syncStageKey(draft),
          run: () => { void runPostSaveSync(draft); },
        });
      } else {
        useAppStore.getState().finishSyncActivity(syncToken, 'synced');
        showToast('账户同步完成');
      }
      if (removedFeeds > 0) showToast(`本次对账移除 ${removedFeeds} 个已在同步账户删除的订阅源`);
    } finally {
      void refreshSyncStatus();
      void refreshSyncQueueStats();
      void useAppStore.getState().refreshSubscriptionOutboxStats();
      void useAppStore.getState().loadSubscriptionCapabilities();
      if (manageSaving) endSaveAndSync(draft.id);
    }
  }

  async function runSaveAndSync(draft: SaveAndSyncDraft): Promise<void> {
    if (isSupersededDraft(draft)) {
      showSupersededDraft();
      return;
    }
    if (!draft.endpoint) {
      showToast('请填写 Endpoint');
      return;
    }
    if ((!draft.username || !draft.password) && !draft.connected) {
      showToast('请填写用户名和密码');
      return;
    }
    if (!beginSaveAndSync(draft.id)) {
      showToast('已有同步操作进行中，请稍候', {
        label: '重试',
        key: saveStageKey(draft),
        run: () => { void runSaveAndSync(draft); },
      });
      return;
    }
    try {
      let result: Awaited<ReturnType<typeof api.syncSave>>;
      try {
        result = await api.syncSave(
          draft.protocol,
          draft.endpoint,
          draft.username,
          draft.password,
          draft.activateVersion,
        );
      } catch (e) {
        showToast(`保存失败：${endpointHint(extractError(e))}`, {
          label: '重试',
          key: saveStageKey(draft),
          run: () => { void runSaveAndSync(draft); },
        });
        const errorCode = extractErrorCode(e);
        if (ownsDraft(draft)) {
          void api.syncPendingConnection().then((p) => {
            if (!ownsDraft(draft)) return;
            setPendingConn(p);
            if (errorCode === 'staleActivation') setActivateVersion(undefined);
          }).catch(() => {});
        }
        return;
      }

      markDraftCommitted(draft);
      const stillOwned = ownsDraft(draft);
      if (stillOwned) {
        formDirtyRef.current = false;
        setPassword('');
        if (result?.firstConnect && result.unboundLocalFeeds > 0) {
          setPendingLocalSync(result.unboundLocalFeeds);
        }
      }
      setActivateVersion((current) => (current === draft.activateVersion ? undefined : current));
      void api.syncPendingConnection().then((p) => {
        if (ownsDraft(draft)) setPendingConn(p);
      }).catch(() => {});
      refreshFormFromStatus();
      showToast(result?.message ?? '已保存，正在后台同步…');
      await runPostSaveSync(draft, false);
    } finally {
      endSaveAndSync(draft.id);
    }
  }

  const doSaveAndSync = () => {
    const draft: SaveAndSyncDraft = {
      id: nextSaveAndSyncDraftId(),
      revision: formRevisionRef.current,
      protocol,
      endpoint: endpoint.trim(),
      username: username.trim(),
      password: password.trim(),
      connected: syncConnected,
      activateVersion,
    };
    const identityChanged = syncConnected && (
      draft.protocol !== (syncProtocol ?? 'greader')
      || normalizedSyncRoot(draft.endpoint) !== normalizedSyncRoot(syncEndpoint ?? '')
      || (draft.username || syncAccount) !== syncAccount
    );
    if (identityChanged) setPendingIdentitySave(draft);
    else void runSaveAndSync(draft);
  };

  const doRetryExpired = async () => {
    const generation = expiredQueueSnapshot?.accountGeneration;
    if (retryExpiredBusyRef.current || generation == null || !syncConnected) return;
    const identity = syncIdentityKey;
    const key = expiredSnapshotKey;
    retryExpiredBusyRef.current = true;
    setRetryingExpired(true);
    try {
      const result = await api.syncRetryExpired(generation);
      if (identity !== syncIdentityRef.current) return;
      if (!result) throw new Error('同步服务未返回重试结果');
      showToast(`已重新排队 ${result.requeued} 项：待推送 ${result.boundPending}，等待身份 ${result.bindableRetry}，仅本机 ${result.localOnly}${result.remainingExpired ? `；仍有 ${result.remainingExpired} 项过期未确认` : ''}。待推送项将在下次同步时重试`);
    } catch (error) {
      if (identity === syncIdentityRef.current) showToast(`重试过期项失败：${extractError(error)}`);
    } finally {
      retryExpiredBusyRef.current = false;
      setRetryingExpired(false);
      void refreshSyncQueueStats();
      if (identity === syncIdentityRef.current) {
        void api.syncQueueStats().then((stats) => {
          if (identity === syncIdentityRef.current) setExpiredSnapshotEntry({ key, stats });
        }).catch(() => {
          if (identity === syncIdentityRef.current) setExpiredSnapshotEntry({ key, stats: null });
        });
      }
    }
  };

  const doApplyPending = () => {
    if (!pendingConn) return;
    markFormEdited();
    if (pendingConn.syncProtocol === 'fever' || pendingConn.syncProtocol === 'greader') {
      setProtocol(pendingConn.syncProtocol);
    }
    if (pendingConn.greaderEndpoint) setEndpoint(pendingConn.greaderEndpoint);
    if (pendingConn.greaderUsername) setUsername(pendingConn.greaderUsername);
    setPassword('');
    setActivateVersion(pendingConn.version);
    showToast('已填入待确认连接信息：请重新输入密码后点「保存并同步」激活');
  };

  const doDismissPending = async () => {
    try {
      await api.syncDismissPendingConnection();
      touchForm();
      setPendingConn(null);
      setActivateVersion(undefined);
      showToast('已忽略配置导入的连接建议');
    } catch (e) {
      showToast(`忽略失败：${extractError(e)}`);
    }
  };

  const doSyncLocal = async () => {
    if (dataMode !== 'tauri') {
      showToast('演示模式不支持同步');
      return;
    }
    setSyncingLocal(true);
    try {
      const result = await api.syncLocalFeeds();
      await reloadFromBackend();
      setPendingLocalSync(0);
      void refreshSyncStatus();
      void refreshSyncQueueStats();
      void useAppStore.getState().refreshSubscriptionOutboxStats();
      if (!result) {
        showToast('同步完成');
      } else if (result.ok) {
        showToast(result.message || '同步完成');
      } else {
        const detail = result.errors.join('；') || result.message || '同步服务返回失败';
        showToast(
          result.failed > 0
            ? `同步本地订阅，${result.failed} 项未同步：${detail}`
            : detail,
          { label: '重试', key: 'sync:local-feeds', run: () => { void doSyncLocal(); } },
        );
      }
    } catch (e) {
      showToast(`同步本地订阅失败：${extractError(e)}`);
    } finally {
      setSyncingLocal(false);
    }
  };

  const doDisconnect = async () => {
    formStatusSeqRef.current += 1;
    setDisconnecting(true);
    try {
      const msg = await api.syncDisconnect();
      useAppStore.getState().applySyncStatus(null);
      useAppStore.setState({ syncSucceededAt: null });
      applyStatusToForm({
        connected: false,
        endpoint: null,
        account: null,
        lastSync: 0,
        protocol: null,
      });
      void useAppStore.getState().refreshSubscriptionOutboxStats();
      void useAppStore.getState().loadSubscriptionCapabilities();
      try {
        await reloadFromBackend();
      } catch (reloadErr) {
        showToast(`已断开连接，但本地刷新失败：${extractError(reloadErr)}`);
        return;
      }
      showToast(msg ?? '已断开连接');
    } catch (e) {
      showToast(`断开失败：${extractError(e)}`);
    } finally {
      void refreshSyncStatus();
      setDisconnecting(false);
    }
  };

  if (dataMode !== 'tauri') {
    return (
      <>
        <div className={styles['settings-group-title']}>同步服务</div>
        <SettingRow title="演示模式" description="同步功能需要运行在 Tauri 客户端内（npm run tauri dev）">
          <span className={styles['about-arch-tag']}>不支持同步</span>
        </SettingRow>
      </>
    );
  }

  const waiting = syncWaiting;
  const failedCount = syncTerminalFailed + syncRetryWait + (subOutboxStats?.failed ?? 0);
  const unresolvedCount =
    syncBindableRetry
    + syncExpiredUnconfirmed
    + (subOutboxStats?.pending ?? 0)
    + (subOutboxStats?.localOnly ?? 0);
  const syncElapsedMs = syncStartedAt == null ? 0 : Math.max(0, syncClock - syncStartedAt);
  const syncProgressLine =
    syncStatus === 'syncing' && syncActivityOwner && syncActivityToken != null
      ? `整轮同步进行中：${syncActivityLabel({
          owner: syncActivityOwner,
          stage: syncStage,
          remoteConfirmed: syncRemoteWriteConfirmed,
          elapsedMs: syncElapsedMs,
        })}`
      : '';
  const syncFailureLine = syncFailure
    ? `上次同步失败于${manualSyncStageName(syncFailure.stage)}：${syncFailure.message}`
    : '';
  const subscriptionUnknown = subOutboxStats == null;
  const subscriptionLine = subscriptionUnknown
    ? '订阅状态未加载（未知）'
    : subscriptionWriteSummary(subOutboxStats, caps?.protocol ?? null);
  const syncStateDesc = [
    syncProgressLine,
    syncFailureLine,
    syncStateSummary(
      {
        waiting: syncWaiting,
        failed: syncTerminalFailed,
        retryWait: syncRetryWait,
        awaitingBinding: syncBindableRetry,
        expired: syncExpiredUnconfirmed,
        lastError: syncQueueLastError,
      },
      syncLastSync,
    ),
    subscriptionLine,
  ]
    .filter(Boolean)
    .join('；');
  const syncStateTag =
    syncStatus === 'syncing' || backgroundSyncing
      ? syncElapsedMs >= SYNC_UNRESPONSIVE_AFTER_MS
        ? '未返回'
        : '同步中'
      : syncStatus === 'error'
        ? '同步失败'
        : failedCount > 0
          ? '失败'
          : waiting > 0
            ? '状态待推送'
            : unresolvedCount > 0
              ? '未同步'
              : subscriptionUnknown
                ? '订阅未知'
                : '本地已保存';

  return (
    <>
      <div className={styles['settings-group-title']}>同步服务</div>
      <SyncStatusCards
        syncConnected={syncConnected}
        syncAccount={syncAccount}
        syncLastSync={syncLastSync}
        syncStateDesc={syncStateDesc}
        syncStateTag={syncStateTag}
        syncExpiredUnconfirmed={syncExpiredUnconfirmed}
        canRetryExpired={expiredQueueSnapshot?.accountGeneration != null}
        retryingExpired={retryingExpired}
        saving={saving}
        pendingConn={pendingConn}
        caps={caps}
        showWritebackDetails={showWritebackDetails}
        onToggleWritebackDetails={() => setShowWritebackDetails((open) => !open)}
        onApplyPending={doApplyPending}
        onDismissPending={() => void doDismissPending()}
        onRetryExpired={() => void doRetryExpired()}
      />
      <SyncConnectionForm
        protocol={protocol}
        endpoint={endpoint}
        username={username}
        password={password}
        syncConnected={syncConnected}
        syncProtocol={syncProtocol}
        syncMode={settings.syncMode}
        autoSync={settings.autoSync}
        testing={testing}
        saving={saving}
        syncingLocal={syncingLocal}
        showActionHelp={showActionHelp}
        onProtocolChange={(next) => {
          markFormEdited();
          setProtocol(next);
        }}
        onEndpointChange={(value) => {
          markFormEdited();
          setEndpoint(value);
        }}
        onUsernameChange={(value) => {
          markFormEdited();
          setUsername(value);
        }}
        onPasswordChange={(value) => {
          markFormEdited();
          setPassword(value);
        }}
        onActionHelpChange={setShowActionHelp}
        onTest={() => void doTest()}
        onSaveAndSync={doSaveAndSync}
        onSyncLocal={() => void doSyncLocal()}
        onRequestDisconnect={() => setConfirmDisconnect(true)}
        onSyncModeChange={(mode) => updateSettings({ syncMode: mode })}
        onAutoSyncChange={(enabled) => updateSettings({ autoSync: enabled })}
      />

      <ConfirmDialog
        open={confirmDisconnect}
        title="断开同步服务"
        description="断开后将移除从同步服务拉取的订阅与文章，并放弃尚未确认的已读/收藏同步队列。本地直连订阅及其已读/收藏值保留，但这些旧意图不会在重连后自动补推。确定断开吗？"
        confirmLabel="断开并清理"
        cancelLabel="取消"
        onConfirm={() => {
          setConfirmDisconnect(false);
          void doDisconnect();
        }}
        onClose={() => setConfirmDisconnect(false)}
      />

      <ConfirmDialog
        open={pendingIdentitySave !== null}
        title="更换同步账户"
        description="更换账户将清理原账户的远端订阅与文章，并放弃尚未确认的已读/收藏同步队列。本地直连订阅及其已读/收藏值保留，旧意图不会迁移或自动补推到新账户。确定更换吗？"
        confirmLabel="更换并清理"
        cancelLabel="取消"
        onConfirm={() => {
          const draft = pendingIdentitySave;
          setPendingIdentitySave(null);
          if (draft) void runSaveAndSync(draft);
        }}
        onClose={() => setPendingIdentitySave(null)}
      />

      <ConfirmDialog
        open={pendingLocalSync > 0}
        title="同步本地订阅到账户"
        description={`检测到本地有 ${pendingLocalSync} 个直连添加的订阅尚未同步到账户。是否现在同步？同步后它们会出现在你的同步账户中，其他设备也能看到。`}
        confirmLabel="同步到账户"
        cancelLabel="取消"
        confirmVariant="primary"
        onConfirm={() => {
          setPendingLocalSync(0);
          void doSyncLocal();
        }}
        onClose={() => setPendingLocalSync(0)}
      />
    </>
  );
}
