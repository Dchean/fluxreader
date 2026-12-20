import { useAppStore } from '../../store';
import { Icons } from '../icons';
import { PALETTES } from './shared';
import styles from '../Settings.module.css';
import ctrl from '../controls.module.css';

/* ---------- TAB 2: 外观 ---------- */

export function AppearanceTab() {
  const settings = useAppStore((s) => s.settings);
  const updateSettings = useAppStore((s) => s.updateSettings);

  return (
    <>
      <div className={styles['settings-group-title']}>主题模式</div>
      <div className={styles['theme-mode-grid']}>
        {/* TASK-100 U4：主题三按钮改用 Icons SVG（日/月/显示器图形，替代原 emoji），颜色走 currentColor */}
        {([
          { id: 'light', label: '浅色模式', icon: Icons.sun },
          { id: 'dark', label: '深色模式', icon: Icons.moon },
          { id: 'auto', label: '跟随系统', icon: Icons.monitor },
        ] as const).map((m) => (
          <button
            key={m.id}
            className={`${ctrl['toggle-action-btn']} ${styles['theme-mode-btn']} ${settings.themeMode === m.id ? styles['theme-active'] : ''}`}
            onClick={() => updateSettings({ themeMode: m.id })}
            aria-pressed={settings.themeMode === m.id}
          >
            <m.icon />
            <span>{m.label}</span>
          </button>
        ))}
      </div>

      <div className={styles['settings-group-title']}>全局配色方案</div>
      <div className={styles['palette-swatches-grid']}>
        {PALETTES.map((p) => (
          <button
            key={p.id}
            className={`${styles['palette-card-btn']} ${settings.palette === p.id ? styles['active'] : ''}`}
            onClick={() => updateSettings({ palette: p.id })}
            aria-pressed={settings.palette === p.id}
          >
            <div className={styles['palette-dot']} style={{ background: p.color }} />
            <span className={styles['palette-name']}>{p.name}</span>
          </button>
        ))}
      </div>
    </>
  );
}
