import { useRef } from 'react';
import { useAppStore } from '../store';
import { Modal } from '../ui';
import { useEnteringClass } from './useEnteringClass';
import { TAB_META } from './settings/shared';
import { GeneralTab } from './settings/GeneralTab';
import { AppearanceTab } from './settings/AppearanceTab';
import { ReadingTab } from './settings/ReadingTab';
import { FeedsTab } from './settings/FeedsTab';
import { AiTab } from './settings/AiTab';
import { SyncTab } from './settings/SyncTab';
import { SettingsSidebarFooter } from './settings/SettingsSidebarFooter';
import { AboutTab } from './settings/AboutTab';
import styles from './Settings.module.css';
import ctrl from './controls.module.css';

/* ============================================================
   设置中心 —— 沉浸式双栏布局，左侧导航 6 分区
   ============================================================ */

export function SettingsModal() {
  const settingsOpen = useAppStore((s) => s.settingsOpen);
  const settingsTab = useAppStore((s) => s.settingsTab);
  const closeSettings = useAppStore((s) => s.closeSettings);
  const switchSettingsTab = useAppStore((s) => s.switchSettingsTab);

  const paneRef = useRef<HTMLDivElement>(null);
  useEnteringClass(paneRef, settingsTab, styles['pane-entering']);

  const meta = TAB_META.find((t) => t.id === settingsTab) ?? TAB_META[0];

  return (
    <Modal open={settingsOpen} onClose={closeSettings} headless keepMounted ariaLabel="设置" layer="modal" className={ctrl['modal-card']}>
      <div className={styles['settings-modal']} data-settings-modal="true">
        <div className={styles['settings-sidebar']} data-settings-sidebar="true">
          <div className={styles['settings-sidebar-header']}>
            <span className={styles['settings-title-text']}>设置</span>
            <span className={ctrl['kbd-tag']}>Ctrl+,</span>
          </div>
          <nav className={styles['settings-nav']}>
            {TAB_META.map((m) => (
              <button
                key={m.id}
                className={`${styles['settings-nav-item']} ${settingsTab === m.id ? styles['active'] : ''}`}
                data-settings-nav="true"
                onClick={() => switchSettingsTab(m.id)}
                aria-current={settingsTab === m.id ? 'page' : undefined}
              >
                <m.icon />
                <span>{m.title}</span>
              </button>
            ))}
          </nav>
          <SettingsSidebarFooter />
        </div>

        <div className={styles['settings-content-area']}>
          <div className={styles['settings-content-header']}>
            <h2 className={styles['settings-pane-title']}>{meta.title}</h2>
            <div className={styles['settings-pane-header-right']}>
              <span className={styles['settings-pane-subtitle']}>{meta.subtitle}</span>
              <button className={`${ctrl['win-btn']} ${ctrl['close']}`} onClick={closeSettings} title="关闭设置 (Esc)">✕</button>
            </div>
          </div>

          <div className={styles['settings-content-pane']} data-settings-content="true" ref={paneRef}>
            {settingsTab === 'general' && <GeneralTab />}
            {settingsTab === 'reading' && (
              <>
                <AppearanceTab />
                <ReadingTab />
              </>
            )}
            {settingsTab === 'feeds' && <FeedsTab />}
            {settingsTab === 'sync' && <SyncTab />}
            {settingsTab === 'ai' && <AiTab />}
            {settingsTab === 'about' && <AboutTab />}
          </div>
        </div>
      </div>
    </Modal>
  );
}
