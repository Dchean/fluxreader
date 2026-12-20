import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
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
import { handleArticleLinkClick, openExternalWithFeedback } from '../../lib/external';
import { Icons } from '../icons';
import { HydrateFailure } from '../HydrateFailure';
import { useCenterDwellAi } from '../useAutomaticAi';
import type { ArticleEntry } from '../../types';
import {
  SOCIAL_COLLAPSED_BODY_HEIGHT,
  SOCIAL_COLLAPSED_CARD_HEIGHT,
  activePlayerOwnsSpace,
  isEntryLocalOnly,
  useLazyHydrate,
} from './cardHelpers';
import { CardTranslationStatus, LocalOnlyBadge } from './cardShared';
import styles from '../Timeline.module.css';
import ctrl from '../controls.module.css';

export const SocialCard = memo(function SocialCard({
  item,
  onSelect,
  cardIndex,
  tabbable,
  onMoveFocus,
  onLayoutHeight,
}: {
  item: ArticleEntry;
  onSelect: (id: string) => void;
  cardIndex: number;
  tabbable: boolean;
  onMoveFocus: (from: number, delta: number) => void;
  onLayoutHeight: (index: number, height: number) => void;
}) {
  const activeArticleId = useAppStore((s) => s.activeArticleId);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const toggleEntryFlag = useAppStore((s) => s.toggleEntryFlag);
  const showToast = useAppStore((s) => s.showToast);
  const openLightbox = useAppStore((s) => s.openLightbox);
  const binding = useAppStore((s) => s.sourceIndex.get(item.feedId) ?? s.feedIndex.get(item.feedId));
  const feedConfig = useAppStore(useShallow((s) => selectFeedConfig(s, item.feedId)));
  const body = useAppStore(useShallow((s) => selectArticleBody(s, item.id)));
  const translatingCard = useAppStore((s) => s.translatingIds[item.id]);
  const translateError = useAppStore((s) => s.translateErrors[item.id] || '');
  const rawTranslated = useAppStore((s) => s.rawTranslatedIds[item.id]);
  const translationState = useAppStore((s) => selectAiProductState(s, item.id, 'translation'));
  const translationSegments = useAppStore((s) => selectAiCacheStatus(s, item.id)?.translationSegments ?? null);
  const aiStatusInput = useAppStore(useShallow((s) => selectAiStatusInput(s, item.id)));
  const hydrateRef = useLazyHydrate(item.id);
  const cardRef = useRef<HTMLDivElement>(null);
  useCenterDwellAi(item.id, cardRef);
  const setCardNode = useCallback(
    (node: HTMLDivElement | null) => {
      hydrateRef.current = node;
      cardRef.current = node;
    },
    [hydrateRef],
  );
  const feedName = binding ? binding.feed.name : '';
  const localOnly = isEntryLocalOnly(syncConnected, binding?.feed.remoteId, item.remoteId);
  const selected = activeArticleId === item.id;
  const [transOverride, setTransOverride] = useState<boolean | null>(null);
  const showTranslate =
    transOverride ??
    (translationState === 'partial' ||
      autoAiBlockOpen(feedConfig.autoTranslate, !!body.translatedContent, !!translatingCard, !!translateError));
  const textRef = useRef<HTMLDivElement>(null);
  const innerRef = useRef<HTMLDivElement>(null);
  const [measurement, setMeasurement] = useState<{ content: string; long: boolean } | null>(null);
  const [expanded, setExpanded] = useState(false);
  const currentMeasurement = measurement?.content === body.content ? measurement : null;
  const contentHtml = useMemo(() => ({ __html: body.content }), [body.content]);
  const translatedHtml = useMemo(() => ({ __html: body.translatedContent }), [body.translatedContent]);
  const hydratingBody = !body.content && (body.state === 'unrequested' || body.state === 'loading');
  const fixedCollapsedHeight = !expanded && !showTranslate;

  useLayoutEffect(() => {
    const el = innerRef.current;
    if (!el) return;
    const content = body.content;
    const measure = () => {
      const long = el.scrollHeight > SOCIAL_COLLAPSED_BODY_HEIGHT;
      setMeasurement((prev) => (prev?.content === content && prev.long === long ? prev : { content, long }));
    };
    let measureFrame = 0;
    const scheduleMeasure = () => {
      if (measureFrame) return;
      measureFrame = requestAnimationFrame(() => {
        measureFrame = 0;
        measure();
      });
    };
    measure();
    const mediaEventNames = ['load', 'error', 'loadedmetadata', 'loadeddata', 'durationchange'];
    const mediaNodes = Array.from(el.querySelectorAll<HTMLImageElement | HTMLVideoElement>('img, video'));
    for (const node of mediaNodes) {
      for (const eventName of mediaEventNames) node.addEventListener(eventName, scheduleMeasure);
    }
    for (const eventName of mediaEventNames) el.addEventListener(eventName, scheduleMeasure, true);
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(scheduleMeasure);
    ro?.observe(el);
    return () => {
      if (measureFrame) cancelAnimationFrame(measureFrame);
      ro?.disconnect();
      for (const node of mediaNodes) {
        for (const eventName of mediaEventNames) node.removeEventListener(eventName, scheduleMeasure);
      }
      for (const eventName of mediaEventNames) el.removeEventListener(eventName, scheduleMeasure, true);
    };
  }, [body.content]);

  const lastReportedLayoutRef = useRef({ index: -1, height: 0 });
  useLayoutEffect(() => {
    const outer = cardRef.current?.parentElement;
    if (!outer) return;
    const report = () => {
      if (!outer.isConnected) return;
      const height = outer.offsetHeight;
      if (height === lastReportedLayoutRef.current.height && cardIndex === lastReportedLayoutRef.current.index) return;
      lastReportedLayoutRef.current = { index: cardIndex, height };
      onLayoutHeight(cardIndex, height);
    };
    report();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(report);
    ro.observe(outer);
    return () => ro.disconnect();
  }, [body.content, body.translatedContent, expanded, showTranslate, cardIndex, onLayoutHeight]);

  useEffect(() => {
    if (body.state === 'unrequested' || body.state === 'loading') return;
    useAppStore.getState().ensureAiStatus(item.id);
  }, [body.state, aiStatusInput, item.id]);

  return (
    <div
      ref={setCardNode}
      className={`${styles['social-card']}${fixedCollapsedHeight ? ` ${styles['social-card-collapsed']}` : ''}${item.isRead ? ` ${styles['read']}` : ''}${selected ? ` ${styles['active-selected']}` : ''}`}
      data-article-card="true"
      data-card-layout="social"
      data-selected={selected ? 'true' : undefined}
      style={fixedCollapsedHeight ? { height: `${SOCIAL_COLLAPSED_CARD_HEIGHT}px` } : undefined}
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
      <div className={styles['social-avatar']}>{feedName.charAt(0) || '?'}</div>
      <div className={styles['social-body']}>
        {item.title && <div className={styles['social-card-title']} title={item.title}>{item.title}</div>}
        <div className={styles['social-author-row']}>
          <strong className={styles['social-author-name']}>{item.author}</strong>
          <span className={styles['social-handle']}>{feedName}</span>
          <span className={styles['social-date']}>{formatRelativeTime(item.publishedAt)}</span>
          {localOnly && <LocalOnlyBadge />}
        </div>
        <div
          ref={textRef}
          id={`social-text-${item.id}`}
          data-social-text="true"
          data-collapsed={expanded ? 'false' : 'true'}
          data-clipped={currentMeasurement?.long && !expanded ? 'true' : undefined}
          className={`${styles['social-text']} ${expanded ? '' : styles['collapsed']} ${hydratingBody ? styles['social-text-loading'] : ''} ${currentMeasurement?.long && !expanded ? styles['social-text-clipped'] : ''}`}
          style={expanded ? undefined : { height: `${SOCIAL_COLLAPSED_BODY_HEIGHT}px` }}
          onClick={(e) => {
            const target = e.target as HTMLElement;
            if (target.tagName === 'IMG') {
              const src = (target as HTMLImageElement).currentSrc || (target as HTMLImageElement).src;
              if (src && /^https?:\/\//.test(src)) {
                e.preventDefault();
                openLightbox(src, undefined, item.url);
              }
              return;
            }
            handleArticleLinkClick(e);
          }}
        >
          <div ref={innerRef} className={styles['social-text-inner']} data-social-text-inner="true">
            {body.content ? (
              <div dangerouslySetInnerHTML={contentHtml} />
            ) : body.state === 'failed' ? (
              <HydrateFailure
                message={body.message}
                onRetry={() => useAppStore.getState().retryHydration(item.id)}
              />
            ) : body.state === 'missing' ? (
              <span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">{body.message}</span>
            ) : body.state === 'ready' || body.state === 'cleared' ? (
              <span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">暂无正文</span>
            ) : (
              <span className={ctrl['hydrate-placeholder']} data-hydrate-placeholder="true">加载正文…</span>
            )}
          </div>
        </div>
        <div className={styles['social-expand-slot']} data-social-expand-slot="true">
          {currentMeasurement?.long && (
            <button
              className={`${styles['notif-expand-btn']} ${styles['social-expand-btn']}`}
              data-social-expand-btn="true"
              aria-expanded={expanded}
              aria-controls={`social-text-${item.id}`}
              onClick={() => setExpanded(!expanded)}
            >
              {expanded ? '收起内容 ▲' : '展开更多 ▼'}
            </button>
          )}
        </div>
        <div className={`${styles['social-translated-block']}${showTranslate ? ` ${styles['show']}` : ''}`} onClick={handleArticleLinkClick}>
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
        <div className={styles['social-actions-bar']}>
          <button
            className={`${styles['social-act-item']} ${item.isStarred ? styles['starred'] : ''}`}
            data-social-star={item.isStarred ? 'starred' : 'unstarred'}
            onClick={() => {
              toggleEntryFlag(item.id, 'isStarred');
            }}
          >
            {item.isStarred ? <Icons.starFilled /> : <Icons.star />}
            <span>{item.isStarred ? '取消收藏' : '收藏'}</span>
          </button>
          <button
            className={`${styles['social-act-item']} ${item.isRead ? styles['act-on'] : ''}`}
            onClick={() => {
              toggleEntryFlag(item.id, 'isRead');
            }}
          >
            <Icons.check />
            <span>{item.isRead ? '标为未读' : '标为已读'}</span>
          </button>
          <button
            className={`${styles['social-act-item']} ${showTranslate ? styles['active-translate'] : ''}`}
            onClick={() => {
              const next = !showTranslate;
              if (next && (translateError || !body.translatedContent)) {
                useAppStore.getState().translateEntry(item.id);
              } else if (body.translatedContent) {
                if (next) useAppStore.getState().translateEntry(item.id);
              }
              setTransOverride(next);
            }}
          >
            <Icons.globe />
            <span>翻译</span>
          </button>
          <button
            className={styles['social-act-item']}
            onClick={() => {
              if (!item.url) {
                showToast('该条目没有原文链接');
                return;
              }
              void openExternalWithFeedback(item.url);
            }}
          >
            <Icons.externalLink />
            <span>查看原文</span>
          </button>
        </div>
      </div>
    </div>
  );
});
