import { useState } from 'react';
import { useAppStore } from '../../store';
import { Dropdown, Modal, Switch } from '../../ui';
import { LAYOUT_OPTIONS } from '../settings/layoutOptions';
import type { ContentLayoutType } from '../../types';
import ctrl from '../controls.module.css';

export function NewCategoryModal() {
  const newCategoryModalOpen = useAppStore((s) => s.newCategoryModalOpen);
  const closeMiniModal = useAppStore((s) => s.closeMiniModal);
  const createCategory = useAppStore((s) => s.createCategory);
  const [name, setName] = useState('');
  const [layout, setLayout] = useState<ContentLayoutType>('article');

  return (
    <Modal
      open={newCategoryModalOpen}
      onClose={() => closeMiniModal('newCategory')}
      headless
      layer="modalChild"
      ariaLabel="新建订阅分类"
      className={ctrl['modal-card']}
    >
      <div className={ctrl['mini-dialog']}>
        <div className={ctrl['mini-dialog-title']}>新建订阅分类</div>

        <div className={ctrl['mini-dialog-field']}>
          <label>分类名称</label>
          <input
            type="text"
            aria-label="分类名称"
            className={ctrl['setting-input']}
            style={{ width: '100%' }}
            placeholder="例如：人工智能前沿、设计影像"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </div>

        <div className={ctrl['mini-dialog-field']}>
          <label>默认内容布局</label>
          <Dropdown
            width={'100%'}
            ariaLabel="默认内容布局"
            value={layout}
            onChange={(v) => setLayout(v as ContentLayoutType)}
            options={LAYOUT_OPTIONS}
          />
        </div>

        <div className={ctrl['mini-dialog-actions']}>
          <button className={ctrl['toggle-action-btn']} onClick={() => closeMiniModal('newCategory')}>取消</button>
          <button
            className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`}
            disabled={!name.trim()}
            onClick={() => {
              if (!name.trim()) return;
              createCategory(name.trim(), layout);
              setName('');
              closeMiniModal('newCategory');
            }}
          >
            创建分类
          </button>
        </div>
      </div>
    </Modal>
  );
}

export function RenameCategoryModal() {
  const open = useAppStore((s) => s.renameCatModalOpen);
  const targetId = useAppStore((s) => s.renameCatTargetId);
  const closeMiniModal = useAppStore((s) => s.closeMiniModal);
  const renameCategory = useAppStore((s) => s.renameCategory);
  const cat = useAppStore((s) => s.categories.find((c) => c.id === s.renameCatTargetId) ?? null);

  return (
    <Modal open={open} onClose={() => closeMiniModal('renameCat')} headless layer="modalChild" ariaLabel="重命名分类" className={ctrl['modal-card']}>
      {cat && (
        <RenameCatModalBody
          key={targetId + String(open)}
          initialName={cat.name}
          onCancel={() => closeMiniModal('renameCat')}
          onSubmit={(name) => {
            renameCategory(targetId, name);
            closeMiniModal('renameCat');
          }}
        />
      )}
    </Modal>
  );
}

function RenameCatModalBody({
  initialName,
  onCancel,
  onSubmit,
}: {
  initialName: string;
  onCancel: () => void;
  onSubmit: (name: string) => void;
}) {
  const [name, setName] = useState(initialName);
  return (
    <div className={ctrl['mini-dialog']}>
      <div className={ctrl['mini-dialog-title']}>重命名分类</div>
      <div className={ctrl['mini-dialog-field']}>
        <label>分类名称</label>
        <input
          type="text"
          aria-label="分类名称"
          className={ctrl['setting-input']}
          style={{ width: '100%' }}
          value={name}
          data-modal-autofocus
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.nativeEvent.isComposing && name.trim()) onSubmit(name);
          }}
        />
      </div>
      <div className={ctrl['mini-dialog-actions']}>
        <button className={ctrl['toggle-action-btn']} onClick={onCancel}>取消</button>
        <button className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`} disabled={!name.trim()} onClick={() => onSubmit(name)}>
          保存
        </button>
      </div>
    </div>
  );
}

export function CloseAskDialog() {
  const visible = useAppStore((s) => s.closeAskVisible);
  const answerCloseAsk = useAppStore((s) => s.answerCloseAsk);
  const dismissCloseAsk = useAppStore((s) => s.dismissCloseAsk);
  const [remember, setRemember] = useState(true);

  return (
    <Modal open={visible} onClose={dismissCloseAsk} headless layer="closeAsk" ariaLabel="关闭 FluxReader" className={ctrl['modal-card']}>
      <div className={ctrl['mini-dialog']}>
        <div className={ctrl['mini-dialog-title']}>关闭 FluxReader</div>
        <div className={ctrl['mini-dialog-hint']} style={{ marginTop: 0 }}>
          可以最小化到系统托盘保持后台刷新，或直接退出程序。
        </div>
        <div className={ctrl['mini-dialog-checkbox-row']} style={{ marginTop: 10 }}>
          <label className={ctrl['mini-dialog-checkbox']}>
            <Switch size="sm" aria-label="记住我的选择" checked={remember} onCheckedChange={(v) => setRemember(v)} />
            记住我的选择（可在 设置 → 通用 修改）
          </label>
        </div>
        <div className={ctrl['mini-dialog-actions']}>
          <button className={ctrl['toggle-action-btn']} onClick={() => answerCloseAsk('exit', remember)}>
            退出 FluxReader
          </button>
          <button className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`} onClick={() => answerCloseAsk('tray', remember)}>
            最小化到托盘
          </button>
        </div>
      </div>
    </Modal>
  );
}
