import { useState } from 'react';
import { LAYOUT_NAMES, useAppStore } from '../../store';
import { categoryAiDefaults } from '../../store/aiPolicy';
import type { SettingsState } from '../../store/types';
import { Dropdown, Modal, Switch } from '../../ui';
import { AiModeSelect } from '../settings/AiModeSelect';
import { LAYOUT_OPTIONS } from '../settings/layoutOptions';
import { LAYOUT_NO_AI } from '../settings/shared';
import { addFeedShowsSyncSwitch, addFeedSyncHint } from '../../lib/copyPolicy';
import {
  normalizeFeedAiMode,
  type CategoryGroup,
  type ContentLayoutType,
  type FeedAiMode,
  type FeedItem,
  type FetchPolicy,
} from '../../types';
import ctrl from '../controls.module.css';

function FeedAiModeFields({
  layout,
  settings,
  category,
  summaryMode,
  translateMode,
  onSummaryChange,
  onTranslateChange,
}: {
  layout: string;
  settings: SettingsState;
  category?: CategoryGroup;
  summaryMode: FeedAiMode;
  translateMode: FeedAiMode;
  onSummaryChange: (mode: FeedAiMode) => void;
  onTranslateChange: (mode: FeedAiMode) => void;
}) {
  if (LAYOUT_NO_AI.has(layout)) return null;
  const { autoSummary, autoTranslate } = categoryAiDefaults(settings, layout as ContentLayoutType, category);
  return (
    <>
      <label className={ctrl['mini-dialog-checkbox']} style={layout === 'social' ? { display: 'none' } : undefined}>
        <AiModeSelect
          mode={summaryMode}
          categoryOn={autoSummary}
          onChange={onSummaryChange}
          title="自动摘要：继承分类默认 / 开启 / 关闭。关闭只阻止尚未发起的自动请求，已发送的请求不会撤销。"
          ariaLabel="自动摘要"
        />
        自动摘要
      </label>
      <label className={ctrl['mini-dialog-checkbox']}>
        <AiModeSelect
          mode={translateMode}
          categoryOn={autoTranslate}
          onChange={onTranslateChange}
          title="自动翻译：继承分类默认 / 开启 / 关闭。关闭只阻止尚未发起的自动请求，已发送的请求不会撤销。"
          ariaLabel="自动翻译"
        />
        自动翻译
      </label>
    </>
  );
}

export function AddFeedModal() {
  const addFeedModalOpen = useAppStore((s) => s.addFeedModalOpen);
  const closeMiniModal = useAppStore((s) => s.closeMiniModal);
  const addFeedTargetCatId = useAppStore((s) => s.addFeedTargetCatId);
  const addFeed = useAppStore((s) => s.addFeed);
  const categories = useAppStore((s) => s.categories);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const syncProtocol = useAppStore((s) => s.syncProtocol);

  return (
    <Modal open={addFeedModalOpen} onClose={() => closeMiniModal('addFeed')} headless layer="modalChild" ariaLabel="添加订阅源" className={ctrl['modal-card']}>
      <AddFeedModalBody
        key={addFeedTargetCatId + String(addFeedModalOpen)}
        initialCatId={addFeedTargetCatId || categories[0]?.id || ''}
        categories={categories}
        syncConnected={syncConnected}
        syncProtocol={syncProtocol}
        onCancel={() => closeMiniModal('addFeed')}
        onSubmit={addFeed}
      />
    </Modal>
  );
}

function AddFeedModalBody({
  initialCatId,
  categories,
  syncConnected,
  syncProtocol,
  onCancel,
  onSubmit,
}: {
  initialCatId: string;
  categories: CategoryGroup[];
  syncConnected: boolean;
  syncProtocol: 'greader' | 'fever' | null;
  onCancel: () => void;
  onSubmit: (
    catId: string,
    url: string,
    title: string,
    layout: string,
    summaryMode: FeedAiMode,
    translateMode: FeedAiMode,
    syncToBackend: boolean,
  ) => void;
}) {
  const settings = useAppStore((s) => s.settings);
  const [url, setUrl] = useState('');
  const [title, setTitle] = useState('');
  const [catId, setCatId] = useState(initialCatId);
  const [layout, setLayout] = useState('inherit');
  const [summaryMode, setSummaryMode] = useState<FeedAiMode>('inherit');
  const [translateMode, setTranslateMode] = useState<FeedAiMode>('inherit');
  const [syncToBackend, setSyncToBackend] = useState(false);
  const [lastSyncProtocol, setLastSyncProtocol] = useState(syncProtocol);
  if (lastSyncProtocol !== syncProtocol) {
    setLastSyncProtocol(syncProtocol);
    if (syncProtocol === 'fever' && syncToBackend) setSyncToBackend(false);
  }
  const curCat = categories.find((c) => c.id === catId);
  const curCatLayout = curCat?.layout ?? 'article';
  const effLayout = layout === 'inherit' ? curCatLayout : layout;

  return (
    <div className={ctrl['mini-dialog']}>
      <div className={ctrl['mini-dialog-title']}>添加订阅源</div>

      <div className={ctrl['mini-dialog-field']}>
        <label>归属分类</label>
        <Dropdown
          width={'100%'}
          ariaLabel="归属分类"
          value={catId}
          onChange={setCatId}
          options={categories.map((c) => ({ value: c.id, label: c.name }))}
        />
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>RSS/Atom 订阅地址</label>
        <input
          type="text"
          aria-label="RSS/Atom 订阅地址"
          className={ctrl['setting-input']}
          style={{ width: '100%' }}
          placeholder="https://example.com/rss.xml"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
        />
        <div className={ctrl['mini-dialog-hint']}>{addFeedSyncHint(syncConnected, syncProtocol)}</div>
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>订阅源名称</label>
        <input
          type="text"
          aria-label="订阅源名称"
          className={ctrl['setting-input']}
          style={{ width: '100%' }}
          placeholder="例如：OpenAI Blog"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
        />
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>内容布局绑定</label>
        <Dropdown
          width={'100%'}
          ariaLabel="内容布局绑定"
          value={layout}
          onChange={setLayout}
          options={[{ value: 'inherit', label: '继承分类布局' }, ...LAYOUT_OPTIONS]}
        />
      </div>

      <div className={ctrl['mini-dialog-checkbox-row']}>
        <FeedAiModeFields
          layout={effLayout}
          settings={settings}
          category={curCat}
          summaryMode={summaryMode}
          translateMode={translateMode}
          onSummaryChange={setSummaryMode}
          onTranslateChange={setTranslateMode}
        />
        {addFeedShowsSyncSwitch(syncConnected, syncProtocol) && (
          <label className={ctrl['mini-dialog-checkbox']}>
            <Switch size="sm" aria-label="同步到账户" checked={syncToBackend} onCheckedChange={(v) => setSyncToBackend(v)} />
            同步到账户
          </label>
        )}
      </div>

      <div className={ctrl['mini-dialog-actions']}>
        <button className={ctrl['toggle-action-btn']} onClick={onCancel}>取消</button>
        <button
          className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`}
          disabled={!url.trim()}
          onClick={() => {
            if (!url.trim()) return;
            onSubmit(catId, url.trim(), title.trim() || url.trim(), layout, summaryMode, translateMode, syncToBackend);
            onCancel();
          }}
        >
          添加订阅
        </button>
      </div>
    </div>
  );
}

export function EditFeedModal() {
  const open = useAppStore((s) => s.editFeedModalOpen);
  const targetId = useAppStore((s) => s.editFeedTargetId);
  const closeMiniModal = useAppStore((s) => s.closeMiniModal);
  const editFeed = useAppStore((s) => s.editFeed);
  const categories = useAppStore((s) => s.categories);
  const binding = useAppStore((s) => (s.editFeedTargetId ? s.feedIndex.get(s.editFeedTargetId) ?? null : null));

  return (
    <Modal open={open} onClose={() => closeMiniModal('editFeed')} headless layer="modalChild" ariaLabel="编辑订阅源" className={ctrl['modal-card']}>
      {binding && (
        <EditFeedModalBody
          key={targetId + String(open)}
          feed={binding.feed}
          curCatId={binding.cat.id}
          categories={categories}
          onCancel={() => closeMiniModal('editFeed')}
          onSubmit={(next) => {
            editFeed(targetId, next);
            closeMiniModal('editFeed');
          }}
        />
      )}
    </Modal>
  );
}

function EditFeedModalBody({
  feed,
  curCatId,
  categories,
  onCancel,
  onSubmit,
}: {
  feed: FeedItem;
  curCatId: string;
  categories: CategoryGroup[];
  onCancel: () => void;
  onSubmit: (next: {
    title: string;
    catId: string;
    layout: string;
    fetchPolicy: FetchPolicy;
    summaryMode: FeedAiMode;
    translateMode: FeedAiMode;
  }) => void;
}) {
  const settings = useAppStore((s) => s.settings);
  const [title, setTitle] = useState(feed.name);
  const [catId, setCatId] = useState(curCatId);
  const [layout, setLayout] = useState<string>(feed.layout);
  const isLocalOnlyFeed = feed.remoteId == null;
  const [fetchPolicy, setFetchPolicy] = useState<FetchPolicy>(
    isLocalOnlyFeed && feed.fetchPolicy === 'remote' ? 'inherit' : (feed.fetchPolicy ?? 'inherit'),
  );
  const curCat = categories.find((c) => c.id === catId);
  const curCatLayout = curCat?.layout ?? 'article';
  const effLayout = layout === 'inherit' ? curCatLayout : layout;
  const [summaryMode, setSummaryMode] = useState<FeedAiMode>(normalizeFeedAiMode(feed.summaryMode));
  const [translateMode, setTranslateMode] = useState<FeedAiMode>(normalizeFeedAiMode(feed.translateMode));

  return (
    <div className={ctrl['mini-dialog']}>
      <div className={ctrl['mini-dialog-title']}>编辑订阅源</div>

      <div className={ctrl['mini-dialog-field']}>
        <label>订阅源地址</label>
        <input type="text" aria-label="订阅源地址" className={ctrl['setting-input']} style={{ width: '100%' }} value={feed.url} disabled />
        <div className={ctrl['mini-dialog-hint']}>地址不可修改（如需更换请删除后重新添加）</div>
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>订阅源名称</label>
        <input
          type="text"
          aria-label="订阅源名称"
          className={ctrl['setting-input']}
          style={{ width: '100%' }}
          placeholder={feed.name}
          value={title}
          onChange={(e) => setTitle(e.target.value)}
        />
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>归属分类</label>
        <Dropdown
          width={'100%'}
          ariaLabel="归属分类"
          value={catId}
          onChange={setCatId}
          options={categories.map((c) => ({ value: c.id, label: c.name }))}
        />
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>内容布局绑定</label>
        <Dropdown
          width={'100%'}
          ariaLabel="内容布局绑定"
          value={layout}
          onChange={setLayout}
          options={[
            { value: 'inherit', label: `继承分类布局（${LAYOUT_NAMES[curCatLayout as ContentLayoutType] ?? curCatLayout}）` },
            ...LAYOUT_OPTIONS,
          ]}
        />
      </div>

      <div className={ctrl['mini-dialog-field']}>
        <label>抓取策略</label>
        <Dropdown
          width={'100%'}
          ariaLabel="抓取策略"
          value={fetchPolicy}
          onChange={(v) => setFetchPolicy(v as FetchPolicy)}
          options={[
            { value: 'inherit', label: '跟随全局同步模式' },
            { value: 'remote', label: '仅跟随远端同步', disabled: isLocalOnlyFeed },
            { value: 'direct', label: '本机直连抓取' },
          ]}
        />
        {isLocalOnlyFeed && (
          <div className={ctrl['mini-dialog-hint']}>纯本地源未绑定同步账户，不可选择「仅跟随远端同步」</div>
        )}
      </div>

      <div className={ctrl['mini-dialog-checkbox-row']}>
        <FeedAiModeFields
          layout={effLayout}
          settings={settings}
          category={curCat}
          summaryMode={summaryMode}
          translateMode={translateMode}
          onSummaryChange={setSummaryMode}
          onTranslateChange={setTranslateMode}
        />
      </div>

      <div className={ctrl['mini-dialog-actions']}>
        <button className={ctrl['toggle-action-btn']} onClick={onCancel}>取消</button>
        <button
          className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`}
          onClick={() => {
            onSubmit({ title, catId, layout, fetchPolicy, summaryMode, translateMode });
          }}
        >
          保存
        </button>
      </div>
    </div>
  );
}
