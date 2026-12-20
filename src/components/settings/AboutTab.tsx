import { useState } from 'react';
import { useAppStore } from '../../store';
import { SettingRow } from '../../ui';
import { openExternalWithFeedback } from '../../lib/external';
import { api, extractError } from '../../lib/api';
import { isComparableVersion, shouldOfferUpdate } from './compareVersions';
import { CacheCleanupSection } from './CacheCleanupSection';
import { DatabaseBackupSection } from './DatabaseBackupSection';
import { PortableBackupSection } from './PortableBackupSection';
import { ShortcutsTab } from './ShortcutsTab';
import styles from '../Settings.module.css';
import ctrl from '../controls.module.css';

/* ---------- TAB 6: 数据与关于 ---------- */

export function AboutTab() {
  const version = useAppStore((s) => s.appVersion);
  const [updateState, setUpdateState] = useState<'idle' | 'checking' | 'available' | 'upToDate' | 'failed'>('idle');
  const [latestInfo, setLatestInfo] = useState<{ version: string; url: string } | null>(null);
  const showToast = useAppStore((s) => s.showToast);

  const checkUpdate = async () => {
    if (updateState === 'checking') return;
    setUpdateState('checking');
    try {
      const local = useAppStore.getState().appVersion;
      if (!isComparableVersion(local)) {
        setUpdateState('failed');
        showToast('无法确定本地版本号，请稍后重试');
        return;
      }
      const res = await api.checkForUpdates();
      if (!res || !isComparableVersion(res.version)) throw new Error('响应缺少可用版本号');
      setLatestInfo({ version: res.version, url: res.url });
      setUpdateState(shouldOfferUpdate(res.version, local) ? 'available' : 'upToDate');
    } catch (e) {
      setUpdateState('failed');
      showToast(`检查更新失败：${extractError(e)}`);
    }
  };

  return (
    <>
      <SettingRow title="客户端版本" description={`FluxReader v${version || '…'}`}>
        <span className={styles['about-arch-tag']}>Tauri 2 + Rust + SQLite</span>
      </SettingRow>
      <SettingRow title="检查更新">
        {updateState === 'checking' ? (
          <span className={styles['about-update-hint']}>正在检查…</span>
        ) : updateState === 'available' && latestInfo ? (
          <button className={`${ctrl['toggle-action-btn']} ${styles['about-update-btn']}`} onClick={() => void openExternalWithFeedback(latestInfo.url)}>
            v{latestInfo.version} 可用 · 前往下载
          </button>
        ) : (
          <button className={`${ctrl['toggle-action-btn']} ${styles['about-update-btn']}`} onClick={() => void checkUpdate()}>
            检查更新
          </button>
        )}
        {updateState === 'upToDate' && <span className={styles['about-update-hint']}>已是最新版本</span>}
        {updateState === 'failed' && <span className={styles['about-update-hint']}>检查失败</span>}
      </SettingRow>
      <PortableBackupSection />
      <CacheCleanupSection />
      <details style={{ marginTop: 16 }}>
        <summary className={styles['settings-group-title']}>本机故障恢复（高级）</summary>
        <DatabaseBackupSection />
      </details>
      <div className={styles['settings-group-title']} style={{ marginTop: 20 }}>快捷键</div>
      <ShortcutsTab />
    </>
  );
}
