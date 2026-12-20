import { useRef, type ChangeEvent } from 'react';
import { useAppStore } from '../../store';
import { isTauri } from '../../lib/api';
import { importOpmlFile } from '../../lib/opmlImport';
import { Button } from '../../ui';
import styles from '../Timeline.module.css';

/** 空资料库 4 路启动引导（仅在无任何订阅源且非加载态时呈现）。 */
export function TimelineEmptyGuide() {
  const categories = useAppStore((s) => s.categories);
  const openAddFeedModal = useAppStore((s) => s.openAddFeedModal);
  const openSettingsTab = useAppStore((s) => s.openSettingsTab);
  const choosePortableBackup = useAppStore((s) => s.choosePortableBackup);
  const showToast = useAppStore((s) => s.showToast);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const handleOpmlFile = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = '';
    if (!file) return;
    void importOpmlFile(file);
  };

  const handleRestorePortable = () => {
    if (!isTauri()) {
      showToast('演示模式不支持恢复便携备份');
      return;
    }
    openSettingsTab('about');
    void choosePortableBackup(false);
  };

  return (
    <div className={styles['timeline-empty-state']} data-testid="empty-library-guide">
      <div style={{ display: 'grid', gap: 16, justifyItems: 'center', maxWidth: 420 }}>
        <span>还没有订阅源，先添加一个</span>
        <input
          ref={fileInputRef}
          type="file"
          accept=".opml,.xml"
          style={{ display: 'none' }}
          onChange={handleOpmlFile}
        />
        <div style={{ display: 'flex', flexWrap: 'wrap', justifyContent: 'center', gap: 8 }}>
          <Button variant="primary" onClick={() => openAddFeedModal(categories[0]?.id ?? '')}>
            添加 RSS 订阅
          </Button>
          <Button onClick={() => fileInputRef.current?.click()}>
            导入 OPML
          </Button>
          <Button onClick={() => openSettingsTab('sync')}>
            连接同步服务
          </Button>
          <Button onClick={handleRestorePortable}>
            恢复便携备份
          </Button>
        </div>
      </div>
    </div>
  );
}
