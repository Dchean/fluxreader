import { useState } from 'react';
import { useAppStore } from '../../store';
import { api, extractError, isTauri } from '../../lib/api';
import type { DatabaseBackupInfo } from '../../lib/api';
import { revealItemInDir } from '../../lib/external';
import { SettingRow } from '../../ui';
import styles from '../Settings.module.css';
import ctrl from '../controls.module.css';

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** 设置中心「关于」页：完整数据库手动备份与恢复边界说明。
 *
 * 备份包含正文与 DPAPI 密文凭据，必须按用户私有数据对待。应用内不提供覆盖式
 * 恢复；恢复要求退出应用后替换主库并移除 WAL/SHM 旁文件，避免半截恢复。
 * Note: 快照保留与恢复边界
 */
export function DatabaseBackupSection() {
  const showToast = useAppStore((s) => s.showToast);
  const [busy, setBusy] = useState(false);
  const [backup, setBackup] = useState<DatabaseBackupInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!isTauri()) return null;

  const createBackup = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const info = await api.createDatabaseBackup();
      setBackup(info);
      showToast('数据库备份已创建');
    } catch (e) {
      const message = extractError(e);
      setError(`备份失败：${message}`);
      showToast(`备份失败：${message}`);
    } finally {
      setBusy(false);
    }
  };

  const reveal = async () => {
    if (!backup || busy) return;
    setBusy(true);
    try {
      await revealItemInDir(backup.path);
    } catch (e) {
      const message = extractError(e);
      setError(`无法打开备份文件夹：${message}`);
      showToast(`无法打开备份文件夹：${message}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <div className={styles['settings-group-title']} style={{ marginTop: 20 }}>本机数据库快照</div>
      <SettingRow
        title="本机故障快照"
        description="仅用于当前 Windows 用户的故障恢复；含加密凭据，换机请使用便携备份"
      >
        <button
          className={ctrl['toggle-action-btn']}
          disabled={busy}
          onClick={() => void createBackup()}
        >
          {busy ? '处理中…' : '创建数据库备份'}
        </button>
      </SettingRow>
      {backup && (
        <div className={`${styles['settings-action-help']} ${styles['database-backup-result']}`} aria-live="polite">
          <div className={styles['database-backup-meta']}>
            备份已创建 · v{backup.fromVersion} → v{backup.toVersion} · {formatBytes(backup.sizeBytes)}
          </div>
          <code className={styles['database-backup-path']}>{backup.path}</code>
          <button className={ctrl['toggle-action-btn']} disabled={busy} onClick={() => void reveal()}>
            在文件夹中显示
          </button>
        </div>
      )}
      {error && (
        <div className={`${styles['settings-action-help']} ${styles['database-backup-error']}`} role="alert">
          {error}
        </div>
      )}
      <SettingRow
        title="本机快照恢复"
        description="此类快照需退出应用后替换文件；换机请使用上方便携恢复"
      />
      <div className={ctrl['mini-dialog-hint']} style={{ marginTop: 8 }}>
        手动快照不会被自动清理，请自行保留所需文件。
      </div>
    </>
  );
}
