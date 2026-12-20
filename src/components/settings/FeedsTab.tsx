import { useEffect, useRef, useState } from 'react';
import { useAppStore, resolveFeedLayout } from '../../store';
import { api } from '../../lib/api';
import { importOpmlFile } from '../../lib/opmlImport';
import { deleteRemoteLine } from '../../lib/syncPill';
import { Icons } from '../icons';
import { ConfirmDialog, Dropdown } from '../../ui';
import { AiModeSelect } from './AiModeSelect';
import { normalizeFeedAiMode } from '../../types';
import { aiCapabilities, categoryAiDefaults, layoutAiDefaults } from '../../store/aiPolicy';
import type { ContentLayoutType } from '../../types';
import { LAYOUT_OPTIONS } from './layoutOptions';
import { LAYOUT_NO_AI, type PendingDelete } from './shared';
import { unknownDeleteImpactWarning } from '../../lib/copyPolicy';
import styles from '../Settings.module.css';
import ctrl from '../controls.module.css';

/* ---------- TAB 4: 订阅 ----------
   交互结构：
   - 分类头点击 → toggleSettingsCatCollapse（store 已补齐该 action）
   - 头部右侧控件区整体 stopPropagation，下拉/开关/按钮不会触发折叠
   - 删除分类/删除订阅源共用同一形态按钮（trash 图标 + danger 文字）
     与同一个 ConfirmDialog 二次确认；确认后执行、自动关闭
   ---------- */

export function FeedsTab() {
  const categories = useAppStore((s) => s.categories);
  const settings = useAppStore((s) => s.settings);
  const openNewCategoryModal = useAppStore((s) => s.openNewCategoryModal);
  const openAddFeedModal = useAppStore((s) => s.openAddFeedModal);
  const openEditFeedModal = useAppStore((s) => s.openEditFeedModal);
  const openRenameCatModal = useAppStore((s) => s.openRenameCatModal);
  const deleteCategory = useAppStore((s) => s.deleteCategory);
  const deleteFeed = useAppStore((s) => s.deleteFeed);
  const updateCatLayout = useAppStore((s) => s.updateCatLayout);
  const updateFeedLayout = useAppStore((s) => s.updateFeedLayout);
  const toggleCatSummary = useAppStore((s) => s.toggleCatSummary);
  const toggleCatTranslate = useAppStore((s) => s.toggleCatTranslate);
  const toggleFeedSummary = useAppStore((s) => s.toggleFeedSummary);
  const toggleFeedTranslate = useAppStore((s) => s.toggleFeedTranslate);
  const toggleSettingsCatCollapse = useAppStore((s) => s.toggleSettingsCatCollapse);
  const showToast = useAppStore((s) => s.showToast);
  const syncConnected = useAppStore((s) => s.syncConnected);
  /** OPT-009 B3：订阅写回能力矩阵（确认弹窗远端语义句的单一事实源）。 */
  const caps = useAppStore((s) => s.subscriptionCapabilities);
  const fileInputRef = useRef<HTMLInputElement>(null);

  /* OPT-009 B3：装载时读取能力矩阵（确认弹窗与 Fever 提示都直接消费它；
     读取失败保持原值——界面省略能力句，不编造远端语义）。 */
  useEffect(() => {
    void useAppStore.getState().loadSubscriptionCapabilities();
  }, []);

  /* OPML 导入：复用共享 importOpmlFile（含 reloadFromBackend({ recapture: true })） */
  const handleOpmlImport = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = ''; // 允许重复选同一文件
    if (!file) return;
    void importOpmlFile(file);
  };

  /* OPML 导出：后端生成 → Blob 下载 */
  const handleOpmlExport = () => {
    void api.opmlExport().then((xml) => {
      if (!xml) { showToast('演示模式不支持导出'); return; }
      const blob = new Blob([xml], { type: 'text/xml' });
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = `fluxreader-subscriptions-${new Date().toISOString().slice(0, 10)}.opml`;
      a.click();
      URL.revokeObjectURL(a.href);
      showToast('OPML 导出完成');
    }).catch(() => showToast('OPML 导出失败'));
  };

  const [pending, setPending] = useState<PendingDelete | null>(null);

  const confirmDelete = () => {
    if (!pending) return;
    if (pending.kind === 'category') deleteCategory(pending.catId);
    else if (pending.feedId) deleteFeed(pending.catId, pending.feedId);
    setPending(null);
  };

  /* 确认弹窗文案：让用户明确知道删的是什么、影响多大。
     OPT-009 B3：远端语义句统一取自 subscription_capabilities（与能力矩阵同源，
     不再写「同步服务端不受影响」——删除现在会产生持久退订意图）；分类删除按
     有无成员分别取「成员逐源退订」与「空分类无可验证远端表达（仅本地）」的
     说明。已连接但 caps 未加载时必须明确“账户影响未知”，不得只留本地后果。 */
  const memberCount = pending?.kind === 'category'
    ? categories.find((c) => c.id === pending.catId)?.feeds.length ?? 0
    : 0;
  const remoteLine = pending
    ? deleteRemoteLine(caps, pending.kind === 'category' ? 'folder' : 'feed', memberCount)
    : null;
  const unknownImpact = unknownDeleteImpactWarning(syncConnected, caps !== null);
  const withRemote = (base: string) => {
    const impact = remoteLine ?? unknownImpact;
    return impact ? `${base}；${impact}。` : `${base}。`;
  };
  const feverLocal = caps?.connected === true && caps.protocol === 'fever';
  const dialogText = pending
    ? pending.kind === 'category'
      ? {
          title: '删除订阅分类',
          message: withRemote(`确定删除分类「${pending.catName}」吗？其下 ${memberCount} 个订阅源将退订；未收藏的本地条目一并移除，收藏条目与读藏状态保留`),
        }
      : {
          title: '删除订阅源',
          message: withRemote(`确定删除订阅源「${pending.feedName}」吗？该源将退订；未收藏的本地条目一并移除，收藏条目与读藏状态保留`),
        }
    : null;

  return (
    <>
      <div className={styles['feeds-tab-toolbar']}>
        <input ref={fileInputRef} type="file" accept=".opml,.xml" style={{ display: 'none' }} onChange={handleOpmlImport} />
        <div className={styles['feeds-tab-actions']}>
          <button className={ctrl['toggle-action-btn']} onClick={() => fileInputRef.current?.click()} title="从 OPML 文件导入订阅">
            导入 OPML
          </button>
          <button className={ctrl['toggle-action-btn']} onClick={handleOpmlExport} title="导出全部订阅为 OPML 文件">
            导出 OPML
          </button>
          <button className={`${ctrl['toggle-action-btn']} ${ctrl['btn-primary']}`} onClick={openNewCategoryModal}>
            + 新建分类
          </button>
        </div>
      </div>

      {/* Fever 的常驻句与操作标题都明确本地边界；完整矩阵在同步页展开。 */}
      {feverLocal && (
        <div className={ctrl['mini-dialog-hint']} style={{ marginTop: 0, marginBottom: 8 }}>
          {caps?.overview}
        </div>
      )}

      {categories.map((cat) => {
        // 组布局不限制源的显式布局；有任何支持能力的成员就必须能在组层关闭。
        const groupSummary = aiCapabilities(cat.layout).summary
          || cat.feeds.some((feed) => aiCapabilities(resolveFeedLayout(feed, cat.layout)).summary);
        const groupTranslate = aiCapabilities(cat.layout).translation
          || cat.feeds.some((feed) => aiCapabilities(resolveFeedLayout(feed, cat.layout)).translation);
        return (
          <div className={styles['feed-group-mgr-box']} key={cat.id}>
            <div className={styles['group-mgr-header']}>
              <button
                className={styles['group-mgr-title']}
                onClick={() => toggleSettingsCatCollapse(cat.id)}
                aria-expanded={!cat.settingsCollapsed}
                title="展开/收起该分类"
              >
                <span className={`${styles['group-mgr-chevron']} ${cat.settingsCollapsed ? styles['collapsed'] : ''}`}>
                  <Icons.chevronDown />
                </span>
                <span>{cat.name}</span>
                <span className={styles['group-mgr-feed-count']}>{cat.feeds.length} 个源</span>
              </button>

              <div className={styles['group-mgr-controls']} onClick={(e) => e.stopPropagation()}>
                <button
                  className={`${ctrl['toggle-action-btn']} ${styles['mgr-act-btn']}`}
                  onClick={() => openAddFeedModal(cat.id)}
                  title={feverLocal
                    ? 'Fever：新订阅仅本地保存，同步服务不会改变'
                    : '在该分类下添加订阅源'}
                >
                  <Icons.plus />
                  {/* TASK-100 U2：叫法统一「添加订阅源」（此前「添加源」） */}
                  <span>添加订阅源</span>
                </button>

                <label
                  className={styles['mgr-checkbox-label']}
                  title="分类默认：自动生成 AI 摘要（继承布局默认；源显式选择优先）"
                  style={!groupSummary ? { display: 'none' } : undefined}
                >
                  <AiModeSelect
                    ariaLabel={`${cat.name}默认自动摘要`}
                    mode={normalizeFeedAiMode(cat.summaryMode)}
                    inheritLabel="继承布局"
                    categoryOn={layoutAiDefaults(settings, cat.layout).autoSummary}
                    onChange={(v) => toggleCatSummary(cat.id, v)}
                  />
                  摘要
                </label>
                <label
                  className={styles['mgr-checkbox-label']}
                  title="分类默认：自动翻译正文（继承布局默认；源显式选择优先）"
                  style={!groupTranslate ? { display: 'none' } : undefined}
                >
                  <AiModeSelect
                    ariaLabel={`${cat.name}默认自动翻译`}
                    mode={normalizeFeedAiMode(cat.translateMode)}
                    inheritLabel="继承布局"
                    categoryOn={layoutAiDefaults(settings, cat.layout).autoTranslate}
                    onChange={(v) => toggleCatTranslate(cat.id, v)}
                  />
                  翻译
                </label>

                <div className={styles['group-mgr-layout-control']}>
                  <Dropdown
                    width={96}
                    ariaLabel={`${cat.name}默认布局`}
                    value={cat.layout}
                    onChange={(v) => updateCatLayout(cat.id, v as ContentLayoutType)}
                    options={LAYOUT_OPTIONS}
                  />
                </div>

                <button
                  className={`${ctrl['toggle-action-btn']} ${ctrl['icon-btn']} ${styles['mgr-icon-btn']}`}
                  title={feverLocal
                    ? 'Fever：分类改名仅本地，同步服务不会改变'
                    : '重命名该分类'}
                  onClick={() => openRenameCatModal(cat.id)}
                >
                  <Icons.edit />
                </button>
                <button
                  className={`${ctrl['toggle-action-btn']} ${ctrl['btn-danger-text']} ${styles['mgr-act-btn']}`}
                  title={feverLocal
                    ? 'Fever：分类删除仅本地，同步服务不会改变'
                    : '删除该分类及其全部订阅源'}
                  onClick={() => setPending({ kind: 'category', catId: cat.id, catName: cat.name })}
                >
                  <Icons.trash />
                  <span>删除</span>
                </button>
              </div>
            </div>

            <div className={`${styles['group-mgr-body']}${cat.settingsCollapsed ? '' : ` ${styles['open']}`}`}>
              {cat.feeds.length === 0 && (
                <div className={styles['group-mgr-empty']}>此分类还没有订阅源</div>
              )}
              {cat.feeds.map((f) => {
                /* AI 开关只对使用 AI 的布局有意义（文章/通知/社交——翻译）；
                   画廊/播客布局下隐藏，避免无效开关误导 */
                const effLayout = f.layout === 'inherit' ? cat.layout : (f.layout as ContentLayoutType);
                const noAi = LAYOUT_NO_AI.has(effLayout);
                return (
                <div className={styles['group-mgr-child-row']} key={f.id}>
                  <div className={styles['group-mgr-feed-info']}>
                    {f.favicon ? (
                      <img src={f.favicon} alt="" className={`${ctrl['feed-favicon']} ${styles['mgr-favicon']}`} referrerPolicy="no-referrer" />
                    ) : (
                      <span className={`${ctrl['feed-favicon-fallback']} ${styles['mgr-favicon']}`}><Icons.dot /></span>
                    )}
                    <div className={styles['group-mgr-feed-text']}>
                      <div className={styles['group-mgr-feed-name']}>{f.name}</div>
                      <div className={styles['group-mgr-feed-url']}>{f.url}</div>
                    </div>
                  </div>
                  <div className={styles['group-mgr-feed-controls']}>
                    {/* OPT-011：源级 AI 开关是三态（继承分类 / 开启 / 关闭）——
                        显式关闭压过分类开启；显示值只取 mode 真值。关闭的生效边界：只阻止尚未发起的
                        自动请求，已发送的请求不会撤销（不声称可撤销已发送内容）。 */}
                    <span
                      className={styles['mgr-ai-mode-label']}
                      style={noAi || effLayout === 'social' ? { display: 'none' } : undefined}
                    >
                      <AiModeSelect
                        mode={normalizeFeedAiMode(f.summaryMode)}
                        categoryOn={categoryAiDefaults(settings, effLayout, cat).autoSummary}
                        onChange={(m) => toggleFeedSummary(cat.id, f.id, m)}
                        title="自动摘要：继承分类默认 / 开启 / 关闭。关闭只阻止尚未发起的自动请求，已发送的请求不会撤销。"
                        ariaLabel={`${f.name}自动摘要`}
                      />
                      摘要
                    </span>
                    <span
                      className={styles['mgr-ai-mode-label']}
                      style={noAi ? { display: 'none' } : undefined}
                    >
                      <AiModeSelect
                        mode={normalizeFeedAiMode(f.translateMode)}
                        categoryOn={categoryAiDefaults(settings, effLayout, cat).autoTranslate}
                        onChange={(m) => toggleFeedTranslate(cat.id, f.id, m)}
                        title="自动翻译：继承分类默认 / 开启 / 关闭。关闭只阻止尚未发起的自动请求，已发送的请求不会撤销。"
                        ariaLabel={`${f.name}自动翻译`}
                      />
                      翻译
                    </span>
                    <Dropdown
                      width={96}
                      ariaLabel={`${f.name}内容布局`}
                      value={f.layout}
                      onChange={(v) => updateFeedLayout(cat.id, f.id, v)}
                      options={[
                        { value: 'inherit', label: '继承组' },
                        ...LAYOUT_OPTIONS,
                      ]}
                    />
                    <button
                      className={`${ctrl['toggle-action-btn']} ${ctrl['icon-btn']} ${styles['mgr-icon-btn']}`}
                      title={feverLocal
                        ? 'Fever：编辑仅本地保存，同步服务不会改变'
                        : '编辑该订阅源（重命名/移动分类/布局/AI 开关）'}
                      onClick={() => openEditFeedModal(f.id)}
                    >
                      <Icons.edit />
                    </button>
                    <button
                      className={`${ctrl['toggle-action-btn']} ${ctrl['btn-danger-text']} ${styles['mgr-act-btn']}`}
                      title={feverLocal
                        ? 'Fever：删除仅本地，同步服务中的订阅不会改变'
                        : '删除该订阅源'}
                      onClick={() => setPending({ kind: 'feed', catId: cat.id, catName: cat.name, feedId: f.id, feedName: f.name })}
                    >
                      <Icons.trash />
                      <span>删除</span>
                    </button>
                  </div>
                </div>
                );
              })}
            </div>
          </div>
        );
      })}

      <ConfirmDialog
        open={pending !== null}
        title={dialogText?.title ?? ''}
        description={dialogText?.message ?? ''}
        confirmLabel="确认删除"
        cancelLabel="取消"
        onConfirm={confirmDelete}
        onClose={() => setPending(null)}
      />
    </>
  );
}
