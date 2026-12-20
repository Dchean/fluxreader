import { useAppStore } from '../../store';
import styles from '../Settings.module.css';

/** 设置侧栏脚部版本号：由 app_bootstrap 写入 store（单一事实源，无硬编码漂移）。 */
export function SettingsSidebarFooter() {
  const version = useAppStore((s) => s.appVersion);
  return <div className={styles['settings-sidebar-footer']}>{`FluxReader v${version || '…'}`}</div>;
}
