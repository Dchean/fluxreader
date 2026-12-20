import { memo } from 'react';
import { useAppStore } from '../../store';
import { isTauri } from '../../lib/api';
import { galleryMediaKey } from '../../lib/galleryMedia';
import { needsImageProxy } from '../../lib/imageProxy';
import { Icons } from '../icons';
import { useImageResource } from '../useImageResource';
import type { ArticleEntry } from '../../types';
import { activePlayerOwnsSpace, isEntryLocalOnly } from './cardHelpers';
import { LocalOnlyBadge } from './cardShared';
import styles from '../Timeline.module.css';
import ctrl from '../controls.module.css';

export const GalleryCard = memo(function GalleryCard({
  item,
  cardIndex,
  tabbable,
  lanes,
  onMoveFocus,
}: {
  item: ArticleEntry;
  cardIndex: number;
  tabbable: boolean;
  lanes: number;
  onMoveFocus: (from: number, delta: number) => void;
}) {
  const toggleEntryFlag = useAppStore((s) => s.toggleEntryFlag);
  const openGalleryLightbox = useAppStore((s) => s.openGalleryLightbox);
  const selectArticle = useAppStore((s) => s.selectArticle);
  const activeArticleId = useAppStore((s) => s.activeArticleId);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const selected = activeArticleId === item.id;
  const binding = useAppStore((s) => s.sourceIndex.get(item.feedId) ?? s.feedIndex.get(item.feedId));
  const feedName = binding?.feed.name ?? '';
  const localOnly = isEntryLocalOnly(syncConnected, binding?.feed.remoteId, item.remoteId);
  const pendingGallery = useAppStore((s) =>
    s.lightboxGallery?.entryId === item.id && !s.lightboxUrl ? s.lightboxGallery.status : null,
  );
  const mediaKey = galleryMediaKey(item);
  const busy = useAppStore((s) => s.libraryRestoreBusy);
  const generation = useAppStore((s) => s.libraryGeneration);
  const { lease, snapshot, retry } = useImageResource(item.imageUrl, item.url, !busy, 1, `${generation}:${mediaKey}`);
  const direct = !item.imageUrl || !isTauri() || !needsImageProxy(item.imageUrl);
  const imgSrc = snapshot.status === 'ready' ? snapshot.src : direct ? item.imageUrl : null;
  const imgFailed = snapshot.status === 'failed';
  const openImage = (target: HTMLElement) => {
    target.focus({ preventScroll: true });
    if (imgFailed) retry();
    selectArticle(item.id);
    openGalleryLightbox(item.id);
  };
  const onImgError = () => lease?.failDecode();
  const imageCount = item.imageCount ?? (item.imageUrl ? 1 : 0);

  return (
    <div
      className={`${styles['gallery-card']} ${item.isRead ? styles['read'] : ''} ${selected ? styles['active-selected'] : ''}`}
      data-article-card="true"
      data-card-layout="image"
      data-selected={selected ? 'true' : undefined}
      data-ctx="article"
      data-id={item.id}
    >
      <div className={styles['gallery-media']}>
        <div
          className={styles['gallery-media-trigger']}
          onClick={(e) => openImage(e.currentTarget)}
          role="button"
          data-card-index={cardIndex}
          tabIndex={tabbable ? 0 : -1}
          aria-label={`预览${item.title}，${imageCount} 张图片`}
          aria-busy={pendingGallery === 'loading'}
          aria-current={selected ? 'true' : undefined}
          onKeyDown={(e) => {
            if (activePlayerOwnsSpace(e)) return;
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              openImage(e.currentTarget);
              return;
            }
            if (e.key === 'ArrowRight') {
              e.preventDefault();
              onMoveFocus(cardIndex, 1);
            } else if (e.key === 'ArrowLeft') {
              e.preventDefault();
              onMoveFocus(cardIndex, -1);
            } else if (e.key === 'ArrowDown') {
              e.preventDefault();
              onMoveFocus(cardIndex, lanes);
            } else if (e.key === 'ArrowUp') {
              e.preventDefault();
              onMoveFocus(cardIndex, -lanes);
            }
          }}
        >
          {imgSrc && !imgFailed ? (
            <img
              key={`${mediaKey}:${imgSrc}`}
              src={imgSrc}
              loading="lazy"
              onError={onImgError}
              alt={item.title}
              referrerPolicy="no-referrer"
            />
          ) : (
            <div
              className={`${styles['gallery-no-image']}${imgFailed ? ` ${ctrl['cover-fallback']}` : ''}`}
              data-cover-fallback={imgFailed ? 'true' : undefined}
              data-cover-state={imgFailed ? 'failed' : 'empty'}
            >
              {pendingGallery === 'loading' || (!direct && !imgFailed && !imgSrc)
                ? '加载图片…'
                : pendingGallery === 'error'
                  ? '图片加载失败，点击重试'
                  : pendingGallery === 'empty'
                    ? '暂无图片，点击重试'
                    : imgFailed
                      ? <span>图片加载失败，点击重试</span>
                      : '无图'}
            </div>
          )}
        </div>
        <button
          className={styles['gallery-image-count']}
          tabIndex={tabbable ? 0 : -1}
          aria-label={`查看全部 ${imageCount} 张图片`}
          onClick={(e) => openImage(e.currentTarget)}
        >
          <Icons.image />
          <span>{imageCount}</span>
        </button>
      </div>
      <div className={styles['gallery-meta']} data-gallery-meta="true">
        <div className={styles['gallery-title']} title={item.title}>{item.title}</div>
        <div className={styles['gallery-meta-row']}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0, flex: 1 }}>
            <span style={{ minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={feedName}>
              {feedName}
            </span>
            {localOnly && <LocalOnlyBadge />}
          </div>
          <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
            <button
              className={`${ctrl['toggle-action-btn']} ${styles['notif-act']} ${item.isStarred ? styles['act-on'] : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                toggleEntryFlag(item.id, 'isStarred');
              }}
              tabIndex={tabbable ? 0 : -1}
              title={item.isStarred ? '取消收藏' : '收藏'}
            >
              <span style={{ color: item.isStarred ? 'var(--star-color)' : 'inherit', display: 'inline-flex' }}>
                {item.isStarred ? <Icons.starFilled /> : <Icons.star />}
              </span>
            </button>
            <button
              className={`${ctrl['toggle-action-btn']} ${styles['notif-act']} ${item.isRead ? styles['act-on'] : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                toggleEntryFlag(item.id, 'isRead');
              }}
              tabIndex={tabbable ? 0 : -1}
            >
              <span>{item.isRead ? '标为未读' : '标为已读'}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
});
