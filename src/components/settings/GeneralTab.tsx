import { useAppStore } from '../../store';
import { getSettingNumericRange } from '../../store/settingsValidation';
import { STARTUP_VIEW_OPTIONS } from '../../types';
import { Dropdown, SettingRow, Switch } from '../../ui';
import { AutoStartSwitch } from './AutoStartSwitch';
import styles from '../Settings.module.css';

/* ---------- TAB 1: 通用 ---------- */

export function GeneralTab() {
  const settings = useAppStore((s) => s.settings);
  const settingsSchema = useAppStore((s) => s.settingsSchema);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const [refreshMin, refreshMax] = getSettingNumericRange(settingsSchema, 'refreshInterval');
  const [concurrencyMin, concurrencyMax] = getSettingNumericRange(settingsSchema, 'fetchConcurrency');

  return (
    <>
      <div className={styles['settings-group-title']}>刷新</div>
      <SettingRow title="自动刷新" description="后台定期检查订阅源更新">
        <Switch checked={settings.autoRefresh} onCheckedChange={(v) => updateSettings({ autoRefresh: v })} />
      </SettingRow>
      <SettingRow title="刷新间隔" description="时间越短，电池消耗越大">
        <div className={styles['range-slider-wrap']}>
          <input
            type="range"
            aria-label="刷新间隔"
            min={refreshMin}
            max={refreshMax}
            value={settings.refreshInterval}
            className={styles['range-input']}
            onChange={(e) => updateSettings({ refreshInterval: Number(e.target.value) })}
          />
          <span className={styles['range-value-tag']}>{settings.refreshInterval} 分钟</span>
        </div>
      </SettingRow>
      <SettingRow title="并发抓取数" description="源多可调高，被限流时调低。">
        <div className={styles['range-slider-wrap']}>
          <input
            type="range"
            aria-label="并发抓取数"
            min={concurrencyMin}
            max={concurrencyMax}
            step={1}
            value={settings.fetchConcurrency}
            className={styles['range-input']}
            onChange={(e) => updateSettings({ fetchConcurrency: Number(e.target.value) })}
          />
          <span className={styles['range-value-tag']}>{settings.fetchConcurrency} 路</span>
        </div>
      </SettingRow>

      <div className={styles['settings-group-title']}>已读行为</div>
      <SettingRow title="打开文章时标为已读">
        <Switch checked={settings.markReadOnOpen} onCheckedChange={(v) => updateSettings({ markReadOnOpen: v })} />
      </SettingRow>
      <SettingRow title="滚动到底部时标为已读" description="正文滚至末尾才算读过">
        <Switch checked={settings.markReadOnScrollBottom} onCheckedChange={(v) => updateSettings({ markReadOnScrollBottom: v })} />
      </SettingRow>
      <SettingRow title="滚动出列表区域时标为已读" description="仅在未读列表中生效">
        <Switch checked={settings.markReadOnScrollOut} onCheckedChange={(v) => updateSettings({ markReadOnScrollOut: v })} />
      </SettingRow>

      <div className={styles['settings-group-title']}>启动</div>
      <AutoStartSwitch />
      <SettingRow title="关闭时最小化到托盘" description="关闭按钮仅隐藏窗口，托盘图标常驻；托盘菜单「退出」才是真正退出">
        <Switch checked={settings.closeToTray} onCheckedChange={(v) => updateSettings({ closeToTray: v })} />
      </SettingRow>
      <SettingRow title="新文章系统通知" description="窗口在后台/托盘时，后台刷新抓到新文章发 Windows 通知">
        <Switch checked={settings.notifyOnNewArticles} onCheckedChange={(v) => updateSettings({ notifyOnNewArticles: v })} />
      </SettingRow>
      <SettingRow title="启动时打开">
        <Dropdown
          width={130}
          value={settings.startupView}
          onChange={(v) => updateSettings({ startupView: v })}
          options={STARTUP_VIEW_OPTIONS}
        />
      </SettingRow>
      <SettingRow title="启动时隐藏已读">
        <Switch checked={settings.hideReadOnStartup} onCheckedChange={(v) => updateSettings({ hideReadOnStartup: v })} />
      </SettingRow>
    </>
  );
}
