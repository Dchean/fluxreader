import type { PendingConnection, SubscriptionCapabilities } from '../../lib/api';
import { subscriptionActionLine } from '../../lib/syncPill';
import { SettingRow } from '../../ui';
import styles from '../Settings.module.css';
import ctrl from '../controls.module.css';

export interface SyncStatusCardsProps {
  syncConnected: boolean;
  syncAccount: string | null;
  syncLastSync: number;
  syncStateDesc: string;
  syncStateTag: string;
  syncExpiredUnconfirmed: number;
  canRetryExpired: boolean;
  retryingExpired: boolean;
  saving: boolean;
  pendingConn: PendingConnection | null;
  caps: SubscriptionCapabilities | null;
  showWritebackDetails: boolean;
  onToggleWritebackDetails: () => void;
  onApplyPending: () => void;
  onDismissPending: () => void;
  onRetryExpired: () => void;
}

export function SyncStatusCards({
  syncConnected,
  syncAccount,
  syncLastSync,
  syncStateDesc,
  syncStateTag,
  syncExpiredUnconfirmed,
  canRetryExpired,
  retryingExpired,
  saving,
  pendingConn,
  caps,
  showWritebackDetails,
  onToggleWritebackDetails,
  onApplyPending,
  onDismissPending,
  onRetryExpired,
}: SyncStatusCardsProps) {
  const accountTag = syncAccount ? `账户 ${syncAccount} · ` : '';

  return (
    <>
      <SettingRow
        title="连接状态"
        description={
          syncConnected
            ? syncAccount
              ? `${accountTag}上次同步 ${syncLastSync > 0 ? new Date(syncLastSync * 1000).toLocaleString() : '从未'}`
              : '未验证：已配置同步服务地址，但缺少账户信息'
            : '未连接（客户端可独立使用：直连抓取、阅读、收藏均正常）'
        }
      >
        <span className={styles['about-arch-tag']}>
          {syncConnected ? (syncAccount ?? '未验证（账户缺失）') : '未连接'}
        </span>
      </SettingRow>

      {pendingConn && (
        <SettingRow
          title="配置导入的连接建议"
          description={`来自配置同步：${pendingConn.syncProtocol === 'fever' ? 'Fever' : 'GReader'} · ${pendingConn.greaderEndpoint ?? '（未提供地址）'} · ${pendingConn.greaderUsername ?? '（未提供用户名）'}。激活需重新输入密码后保存，当前连接不受影响。`}
        >
          <div className={styles['settings-action-row']}>
            <button className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`} disabled={saving} onClick={onApplyPending}>
              填入表单并激活
            </button>
            <button className={ctrl['toggle-action-btn']} disabled={saving} onClick={onDismissPending}>
              忽略
            </button>
          </div>
        </SettingRow>
      )}

      <SettingRow title="同步状态" description={syncStateDesc}>
        <div className={styles['settings-action-row']}>
          <span className={styles['about-arch-tag']}>{syncStateTag}</span>
          {syncExpiredUnconfirmed > 0 && syncConnected && (
            <button
              className={ctrl['toggle-action-btn']}
              disabled={saving || retryingExpired || !canRetryExpired}
              title="按当前本地已读与收藏状态重新排队；没有远端身份的项仍需等待绑定"
              onClick={onRetryExpired}
            >
              {retryingExpired ? '正在重排…' : '重试过期项'}
            </button>
          )}
        </div>
      </SettingRow>

      {caps?.connected && (
        <>
          <SettingRow title="订阅写回" description={caps.overview}>
            <span className={styles['about-arch-tag']}>{caps.protocol === 'fever' ? '仅本地' : '写回账户'}</span>
          </SettingRow>
          <div className={styles['subscription-details-toggle']}>
            <button
              className={ctrl['toggle-action-btn']}
              aria-expanded={showWritebackDetails}
              aria-controls="subscription-writeback-details"
              onClick={onToggleWritebackDetails}
            >
              {showWritebackDetails ? '收起写回细节' : '查看写回细节'}
            </button>
          </div>
          {showWritebackDetails && (
            <div id="subscription-writeback-details" className={styles['subscription-details-body']}>
              <div>{subscriptionActionLine(caps)}</div>
              {caps.limitations.map((l) => (
                <div key={l.code}>· {l.detail}</div>
              ))}
            </div>
          )}
        </>
      )}
    </>
  );
}
