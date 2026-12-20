import { memo } from 'react';
import { podcastClickAction, useAppStore } from '../../store';
import { formatDuration } from '../../lib/format';
import { Icons } from '../icons';
import { CoverImage } from '../CoverImage';
import type { ArticleEntry } from '../../types';
import { activePlayerOwnsSpace, isEntryLocalOnly } from './cardHelpers';
import { LocalOnlyBadge } from './cardShared';
import styles from '../Timeline.module.css';
import ctrl from '../controls.module.css';

export const PodcastCard = memo(function PodcastCard({
  item,
  cardIndex,
  tabbable,
  onMoveFocus,
}: {
  item: ArticleEntry;
  cardIndex: number;
  tabbable: boolean;
  onMoveFocus: (from: number, delta: number) => void;
}) {
  const playPodcastEpisode = useAppStore((s) => s.playPodcastEpisode);
  const togglePlayerPlay = useAppStore((s) => s.togglePlayerPlay);
  const activeArticleId = useAppStore((s) => s.activeArticleId);
  const syncConnected = useAppStore((s) => s.syncConnected);
  const selected = activeArticleId === item.id;
  const binding = useAppStore((s) => s.sourceIndex.get(item.feedId) ?? s.feedIndex.get(item.feedId));
  const feedName = binding?.feed.name ?? '';
  const localOnly = isEntryLocalOnly(syncConnected, binding?.feed.remoteId, item.remoteId);

  const play = () => {
    const audioUrl = item.enclosureUrl ?? '';
    const cur = useAppStore.getState().player;
    if (podcastClickAction(cur.isActive, cur.audioUrl, audioUrl) === 'toggle') {
      togglePlayerPlay();
      return;
    }
    playPodcastEpisode(item.title, feedName, item.cover ?? '', audioUrl, item.id);
  };

  return (
    <div
      className={`${styles['podcast-card']} ${item.isRead ? styles['read'] : ''} ${selected ? styles['active-selected'] : ''}`}
      data-article-card="true"
      data-card-layout="podcast"
      data-selected={selected ? 'true' : undefined}
      onClick={play}
      role="button"
      data-card-index={cardIndex}
      tabIndex={tabbable ? 0 : -1}
      aria-current={selected ? 'true' : undefined}
      onKeyDown={(e) => {
        if (activePlayerOwnsSpace(e)) return;
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          play();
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
      data-id={item.id}
    >
      <CoverImage
        src={item.cover}
        articleId={item.id}
        pageUrl={item.url}
        className={styles['podcast-cover-box']}
        alt="cover"
        loading="lazy"
        empty={<div className={`${styles['podcast-cover-box']} ${ctrl['cover-fallback']}`} data-cover-fallback="true" data-cover-state="empty" aria-hidden="true" />}
      />
      <div style={{ flex: 1, minWidth: 0 }}>
        <div className={styles['podcast-show-name']} style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
          <span>
            {feedName}
            {item.durationSec != null && ` · ${formatDuration(item.durationSec)}`}
          </span>
          {localOnly && <LocalOnlyBadge />}
        </div>
        <div className={styles['podcast-title']} title={item.title}>{item.title}</div>
        <div className={styles['podcast-desc']}>{item.snippet}</div>
      </div>
      <div className={ctrl['podcast-play-circle']}>
        <Icons.play />
      </div>
    </div>
  );
});
