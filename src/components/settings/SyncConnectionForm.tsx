import { Dropdown, SettingRow, Switch } from '../../ui';
import { ENDPOINT_DESC, ENDPOINT_PLACEHOLDER } from './endpointHint';
import type { SyncMode } from '../../types';
import styles from '../Settings.module.css';
import ctrl from '../controls.module.css';

export interface SyncConnectionFormProps {
  protocol: 'greader' | 'fever';
  endpoint: string;
  username: string;
  password: string;
  syncConnected: boolean;
  syncProtocol: 'greader' | 'fever' | null;
  syncMode: SyncMode;
  autoSync: boolean;
  testing: boolean;
  saving: boolean;
  syncingLocal: boolean;
  showActionHelp: boolean;
  onProtocolChange: (protocol: 'greader' | 'fever') => void;
  onEndpointChange: (value: string) => void;
  onUsernameChange: (value: string) => void;
  onPasswordChange: (value: string) => void;
  onActionHelpChange: (visible: boolean) => void;
  onTest: () => void;
  onSaveAndSync: () => void;
  onSyncLocal: () => void;
  onRequestDisconnect: () => void;
  onSyncModeChange: (mode: SyncMode) => void;
  onAutoSyncChange: (enabled: boolean) => void;
}

export function SyncConnectionForm({
  protocol,
  endpoint,
  username,
  password,
  syncConnected,
  syncProtocol,
  syncMode,
  autoSync,
  testing,
  saving,
  syncingLocal,
  showActionHelp,
  onProtocolChange,
  onEndpointChange,
  onUsernameChange,
  onPasswordChange,
  onActionHelpChange,
  onTest,
  onSaveAndSync,
  onSyncLocal,
  onRequestDisconnect,
  onSyncModeChange,
  onAutoSyncChange,
}: SyncConnectionFormProps) {
  return (
    <>
      <SettingRow
        title="同步协议"
        description="Fever / GReader 均用「API 密码」，非登录密码"
      >
        <Dropdown
          width={220}
          value={protocol}
          onChange={(v) => onProtocolChange(v === 'fever' ? 'fever' : 'greader')}
          options={[
            { value: 'greader', label: 'Google Reader（推荐）' },
            { value: 'fever', label: 'Fever' },
          ]}
        />
      </SettingRow>
      <SettingRow
        title="同步服务地址"
        description={ENDPOINT_DESC}
      >
        <input
          type="text"
          aria-label="同步服务地址"
          className={ctrl['setting-input']}
          placeholder={ENDPOINT_PLACEHOLDER}
          value={endpoint}
          onChange={(e) => onEndpointChange(e.target.value)}
        />
      </SettingRow>
      <SettingRow
        title="用户名"
        description="同步服务生成的 API 用户名；Miniflux 在「集成」页查看（非登录密码）"
      >
        <input
          type="text"
          aria-label="用户名"
          className={ctrl['setting-input']}
          placeholder="集成用户名"
          value={username}
          onChange={(e) => onUsernameChange(e.target.value)}
        />
      </SettingRow>
      <SettingRow
        title="密码"
        description={
          syncConnected
            ? '已保存且不回显。留空保持密码；填写新值只更新密码；换账号需同时改地址或用户名。'
            : undefined
        }
      >
        <input
          type="password"
          aria-label="密码"
          className={ctrl['setting-input']}
          placeholder={syncConnected ? '●●●●●●●●（已保存）' : '密码'}
          value={password}
          onChange={(e) => onPasswordChange(e.target.value)}
        />
      </SettingRow>
      <div
        className={styles['settings-action-block']}
        onFocus={() => onActionHelpChange(true)}
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
            onActionHelpChange(false);
          }
        }}
        onMouseEnter={() => onActionHelpChange(true)}
        onMouseLeave={() => onActionHelpChange(false)}
      >
        <div className={styles['settings-action-row']}>
          <button
            className={ctrl['toggle-action-btn']}
            disabled={testing || saving}
            onClick={onTest}
            title="只验证登录与地址，不会保存配置，也不拉取订阅或文章"
            aria-describedby="sync-test-help"
          >
            {testing ? '测试中…' : '测试连接'}
          </button>
          <button
            className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`}
            disabled={testing || saving}
            onClick={onSaveAndSync}
            title="保存后拉取订阅、阅读状态与文章并刷新内容；不会推送已有本地订阅"
            aria-describedby="sync-save-help"
          >
            {saving ? '保存中…' : '保存并同步'}
          </button>
          {syncConnected && syncProtocol !== 'fever' && (
            <button
              className={ctrl['toggle-action-btn']}
              disabled={syncingLocal || saving}
              onClick={onSyncLocal}
              title="把本地直连添加的订阅推送到同步账户（已绑定的自动跳过）"
            >
              {syncingLocal ? '同步中…' : '同步本地订阅'}
            </button>
          )}
          {syncConnected && (
            <button className={ctrl['toggle-action-btn']} disabled={testing || saving} onClick={onRequestDisconnect}>
              断开连接
            </button>
          )}
        </div>
        <div
          id="sync-action-help"
          className={styles['settings-action-help']}
          hidden={!showActionHelp}
          role="note"
        >
          <p id="sync-test-help">测试连接：只验证登录与地址，不会保存配置，也不拉取订阅或文章。</p>
          <p id="sync-save-help">保存并同步：保存后拉取订阅、阅读状态与文章并刷新内容；不会推送已有本地订阅。</p>
        </div>
      </div>

      <div className={styles['settings-group-title']} style={{ marginTop: 20 }}>自动同步</div>
      <SettingRow
        title="同步模式"
        description="本机抓取：离线可用；跟随同步服务：多设备一致"
      >
        <Dropdown
          width={130}
          value={syncMode}
          onChange={(v) => onSyncModeChange(v as SyncMode)}
          options={[
            { value: 'follow_remote', label: '跟随同步服务' },
            { value: 'local_direct', label: '本机抓取' },
          ]}
        />
      </SettingRow>
      <SettingRow title="后台自动同步" description="按刷新间隔增量同步账户状态">
        <Switch checked={autoSync} onCheckedChange={onAutoSyncChange} />
      </SettingRow>
    </>
  );
}
