import { memo, useEffect, useMemo, useState } from 'react';
import { useShallow } from 'zustand/react/shallow';
import {
  autoAiBlockOpen,
  selectAiCacheStatus,
  selectAiProductState,
  selectAiStatusInput,
  selectArticleBody,
  selectFeedConfig,
  useAppStore,
} from '../../store';
import { formatRelativeTime } from '../../lib/format';
import { handleArticleLinkClick } from '../../lib/external';
import { Icons } from '../icons';
import { HydrateFailure } from '../HydrateFailure';
import { useCenterDwellAi } from '../useAutomaticAi';
import type { ArticleEntry } from '../../types';
import { activePlayerOwnsSpace, isEntryLocalOnly, useLazyHydrate } from './cardHelpers';
import { CardTranslationStatus, LocalOnlyBadge } from './cardShared';
import styles from '../Timeline.module.css';
import ctrl from '../controls.module.css';

export const NotifCard = memo(function NotifCard({
  item,
  onSelect,
  cardIndex,
  tabbable,
  onMoveFocus,
}: {
  item: ArticleEntry;
  onSelect: (id: string) => void;
  cardIndex: number;
  tabbable: boolean;
  onMoveFocus: (from: number, delta: number) => void;
}) {
  const feedConfig = useAppStore(useShallow((s) => selectFeedConfig(s, item.feedId)));
  const activeArticleId = useAppStore((s) => s.activeArticleId);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const selected = activeArticleId === item.id;
  const toggleEntryFlag = useAppStore((s) => s.toggleEntryFlag);
  const summarizeEntry = useAppStore((s) => s.summarizeEntry);
  const binding = useAppStore((s) => s.sourceIndex.get(item.feedId) ?? s.feedIndex.get(item.feedId));
  const feedName = binding?.feed.name ?? '';
  const localOnly = isEntryLocalOnly(syncConnected, binding?.feed.remoteId, item.remoteId);
  const summaryGenerating = useAppStore((s) => s.summarizingIds[item.id]);
  const summaryError = useAppStore((s) => s.summaryErrors[item.id] || '');
  const summaryState = useAppStore((s) => selectAiProductState(s, item.id, 'summary'));
  const translationState = useAppStore((s) => selectAiProductState(s, item.id, 'translation'));
  const translationSegments = useAppStore((s) => selectAiCacheStatus(s, item.id)?.translationSegments ?? null);
  const aiStatusInput = useAppStore(useShallow((s) => selectAiStatusInput(s, item.id)));
  const [summaryOverride, setSummaryOverride] = useState<boolean | null>(null);
  const [transOverride, setTransOverride] = useState<boolean | null>(null);
  const translatingCard = useAppStore((s) => s.translatingIds[item.id]);
  const rawTranslated = useAppStore((s) => s.rawTranslatedIds[item.id]);
  const [expanded, setExpanded] = useState(false);
  const translateError = useAppStore((s) => s.translateErrors[item.id] || '');
  const hydrateRef = useLazyHydrate(item.id);
  useCenterDwellAi(item.id, hydrateRef);
  const body = useAppStore(useShallow((s) => selectArticleBody(s, item.id)));
  const fullText = body.content
    ? body.content.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim()
    : '';
  const displayText = expanded && fullText ? fullText : item.snippet;
  const translatedHtml = useMemo(() => ({ __html: body.translatedContent }), [body.translatedContent]);
  const summaryOpen =
    summaryOverride ??
    autoAiBlockOpen(feedConfig.autoSummary, !!body.aiSummary, summaryGenerating, !!summaryError);
  const transShow =
    transOverride ??
    (translationState === 'partial' ||
      autoAiBlockOpen(feedConfig.autoTranslate, !!body.translatedContent, !!translatingCard, !!translateError));
  const isLong = (fullText || item.snippet || '').length > 120;

  useEffect(() => {
    if (body.state === 'unrequested' || body.state === 'loading') return;
    useAppStore.getState().ensureAiStatus(item.id);
  }, [body.state, aiStatusInput, item.id]);

  return (
    <div
      ref={hydrateRef}
      className={`${styles['notif-card']} ${item.isRead ? styles['read'] : ''} ${selected ? styles['active-selected'] : ''}`}
      data-article-card="true"
      data-card-layout="notification"
      data-selected={selected ? 'true' : undefined}
      data-ctx="article"
      data-id={item.id}
      role="article"
      data-card-index={cardIndex}
      tabIndex={tabbable ? 0 : -1}
      aria-current={selected ? 'true' : undefined}
      onKeyDown={(e) => {
        if (activePlayerOwnsSpace(e)) return;
        if (e.key === 'Enter' || e.key === ' ') {
          if (e.target === e.currentTarget) {
            e.preventDefault();
            onSelect(item.id);
          }
          return;
        }
        if (e.key === 'ArrowDown' || e.key === 'ArrowRight') {
          e.preventDefault();
          onMoveFocus(cardIndex, 1);
        } else if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') {
          e.preventDefault();
          onMoveFocus(cardIndex, -1);
        }
      }}
    >
      <div className={styles['notif-card-header-row']}>
        <div className={styles['notif-title']}>{item.title}</div>
        <div className={styles['notif-top-actions']}>
          <button
            className={`${ctrl['toggle-action-btn']} ${styles['notif-act']} ${summaryOpen ? styles['act-on'] : ''}`}
            onClick={() => {
              if (!summaryOpen) summarizeEntry(item.id);
              setSummaryOverride(!summaryOpen);
            }}
          >
            <Icons.spark />
            <span>摘要</span>
          </button>
          <button
            className={`${ctrl['toggle-action-btn']} ${styles['notif-act']} ${transShow ? styles['act-on'] : ''}`}
            onClick={() => {
              const next = !transShow;
              if (next && (translateError || !body.translatedContent)) {
                useAppStore.getState().translateEntry(item.id);
              } else if (next && body.translatedContent) {
                const { dataMode, translateEntry } = useAppStore.getState();
                if (dataMode === 'tauri') translateEntry(item.id);
              }
              setTransOverride(next);
            }}
          >
            <Icons.globe />
            <span>翻译</span>
          </button>
          <button
            className={`${ctrl['toggle-action-btn']} ${styles['notif-act']} ${item.isRead ? styles['act-on'] : ''}`}
            onClick={() => toggleEntryFlag(item.id, 'isRead')}
          >
            <Icons.check />
            <span>{item.isRead ? '标为未读' : '标为已读'}</span>
          </button>
        </div>
      </div>

      <div className={styles['notif-meta-row']} style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
        <span>{feedName} · {formatRelativeTime(item.publishedAt)}</span>
        {localOnly && <LocalOnlyBadge />}
      </div>

      <div className={`${styles['notif-ai-box']} ${summaryOpen ? styles['open'] : ''}`}>
        <div className={styles['notif-ai-label']}>
          <Icons.spark />
          <span>摘要</span>
          {summaryState === 'stale' ? (
            <>
              <span
                className={ctrl['ai-unverified-tag']}
                title="该摘要与当前模型/提示词/正文不匹配（或没有缓存签名）——重新生成后更新为已验证版本"
              >
                已过期
              </span>
              <button className={ctrl['ai-retry-btn']} onClick={() => summarizeEntry(item.id)}>重新生成</button>
            </>
          ) : null}
        </div>
        {summaryError ? (
          <div className={ctrl['ai-error-row']}>
            <span className={ctrl['ai-error-text']} title={summaryError}>摘要生成失败：{summaryError}</span>
            <button className={ctrl['ai-retry-btn']} onClick={() => summarizeEntry(item.id)}>重试</button>
          </div>
        ) : summaryGenerating && !body.aiSummary ? (
          <div className={`${styles['notif-ai-text']} ${ctrl['ai-generating-hint']}`}>正在生成摘要…</div>
        ) : body.state === 'cleared' && !body.aiSummary ? (
          <div className={`${styles['notif-ai-text']} ${ctrl['ai-generating-hint']}`}>AI 缓存已清空，可重新生成</div>
        ) : (
          <div className={styles['notif-ai-text']}>{body.aiSummary}</div>
        )}
      </div>

      {fullText ? (
        <div className={`${styles['notif-body-text']} ${isLong && !expanded ? styles['collapsed'] : ''}`}>{displayText}</div>
      ) : body.state === 'failed' ? (
        <HydrateFailure
          message={body.message}
          onRetry={() => useAppStore.getState().retryHydration(item.id)}
        />
      ) : item.snippet ? (
        <div className={`${styles['notif-body-text']} ${isLong && !expanded ? styles['collapsed'] : ''}`}>{displayText}</div>
      ) : body.state === 'missing' ? (
        <div className={styles['notif-body-text']}><span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">{body.message}</span></div>
      ) : body.state === 'ready' || body.state === 'cleared' ? (
        <div className={styles['notif-body-text']}><span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">暂无正文</span></div>
      ) : (
        <div className={styles['notif-body-text']}><span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">加载正文…</span></div>
      )}

      <div className={`${styles['notif-translated-block']} ${transShow ? styles['show'] : ''}`} onClick={handleArticleLinkClick}>
        {rawTranslated ? (
          <span>{body.translatedContent}</span>
        ) : body.state === 'cleared' && !body.translatedContent ? (
          <span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">AI 缓存已清空，可重新生成</span>
        ) : (
          <span dangerouslySetInnerHTML={translatedHtml} />
        )}
        <CardTranslationStatus
          translatingCard={translatingCard}
          translateError={translateError && !translatingCard ? translateError : ''}
          translationState={translationState}
          translationSegments={translationSegments}
          retryButton={<button className={ctrl['ai-retry-btn']} onClick={() => useAppStore.getState().translateEntry(item.id)}>重试</button>}
          onTranslate={() => useAppStore.getState().translateEntry(item.id)}
          onClear={() => void useAppStore.getState().clearAiProduct(item.id, 'translation')}
        />
      </div>

      {isLong && (body.state !== 'failed' || !!fullText) && (
        <button className={styles['notif-expand-btn']} onClick={() => setExpanded(!expanded)}>
          {expanded ? '收起内容 ▲' : '展开更多 ▼'}
        </button>
      )}
    </div>
  );
});
