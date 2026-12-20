import { memo } from 'react';
import { useAppStore } from '../../store';
import { formatRelativeTime } from '../../lib/format';
import { Icons } from '../icons';
import { CoverImage } from '../CoverImage';
import type { ArticleEntry } from '../../types';
import { activePlayerOwnsSpace, isEntryLocalOnly } from './cardHelpers';
import { LocalOnlyBadge } from './cardShared';
import styles from '../Timeline.module.css';

export const ArticleCard = memo(function ArticleCard({
  art,
  onSelect,
  cardIndex,
  tabbable,
  onMoveFocus,
}: {
  art: ArticleEntry;
  onSelect: (id: string) => void;
  cardIndex: number;
  tabbable: boolean;
  onMoveFocus: (from: number, delta: number) => void;
}) {
  const activeArticleId = useAppStore((s) => s.activeArticleId);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const binding = useAppStore((s) => s.sourceIndex.get(art.feedId) ?? s.feedIndex.get(art.feedId));
  const feedName = binding?.feed.name ?? '';
  const localOnly = isEntryLocalOnly(syncConnected, binding?.feed.remoteId, art.remoteId);
  const selected = activeArticleId === art.id;

  return (
    <div
      className={`${styles['article-card']} ${art.isRead ? styles['read'] : ''} ${selected ? styles['active-selected'] : ''}`}
      data-article-card="true"
      data-card-layout="article"
      data-selected={selected ? 'true' : undefined}
      onClick={() => onSelect(art.id)}
      role="button"
      data-card-index={cardIndex}
      tabIndex={tabbable ? 0 : -1}
      aria-current={selected ? 'true' : undefined}
      onKeyDown={(e) => {
        if (activePlayerOwnsSpace(e)) return;
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          onSelect(art.id);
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
      data-ctx="article"
      data-id={art.id}
    >
      <div className={styles['card-meta-top']}>
        <span className={styles['source-tag']}>{feedName}</span>
        <span>·</span>
        <span>{formatRelativeTime(art.publishedAt)}</span>
        {localOnly && <LocalOnlyBadge />}
        {art.tags.map((t) => (
          <span key={t} className={styles['card-tag-badge']}>{t}</span>
        ))}
      </div>
      <div className={styles['card-main-content']}>
        <div className={styles['card-text-col']}>
          <h4 className={styles['card-title']} title={art.title}>{art.title}</h4>
          <p className={styles['card-snippet']} title={art.snippet}>{art.snippet}</p>
        </div>
        <CoverImage src={art.cover} articleId={art.id} pageUrl={art.url} className={styles['card-cover-thumb']} alt="cover" loading="lazy" />
      </div>
      <div className={styles['card-footer']}>
        <span>{art.author}</span>
        {art.isStarred && (
          <span className={styles['card-starred-flag']} title="已收藏"><Icons.starFilled /></span>
        )}
      </div>
    </div>
  );
});
