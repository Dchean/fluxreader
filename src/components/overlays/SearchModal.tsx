import { useEffect, useMemo, useRef, useState } from 'react';
import { useAppStore } from '../../store';
import { api, articleRowToEntry } from '../../lib/api';
import { Icons } from '../icons';
import { Modal } from '../../ui';
import type { ArticleEntry } from '../../types';
import { anchorScopeNav } from '../anchorScopeNav';
import { refreshAllLabel, searchErrorVisible } from '../../lib/copyPolicy';
import styles from '../Overlays.module.css';
import ctrl from '../controls.module.css';

const EMPTY_RESULTS: ArticleEntry[] = [];

export function SearchModal() {
  const searchOpen = useAppStore((s) => s.searchOpen);
  const closeSearch = useAppStore((s) => s.closeSearch);

  return (
    <Modal open={searchOpen} onClose={closeSearch} headless width={580} ariaLabel="搜索与命令面板" layer="modal" className={ctrl['modal-card']}>
      <SearchModalBody key={String(searchOpen)} onClose={closeSearch} />
    </Modal>
  );
}

interface PaletteItem {
  id: string;
  group: 'command' | 'feed' | 'article';
  label: string;
  hint: string;
  run: () => void;
}

function SearchModalBody({ onClose }: { onClose: () => void }) {
  const [q, setQ] = useState('');
  const [debounced, setDebounced] = useState('');
  const [results, setResults] = useState<ArticleEntry[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchNonce, setSearchNonce] = useState(0);
  const [cursor, setCursor] = useState(0);
  const [searchError, setSearchError] = useState(false);
  const feedIndex = useAppStore((s) => s.feedIndex);
  const sourceIndex = useAppStore((s) => s.sourceIndex);
  const syncMode = useAppStore((s) => s.settings.syncMode);
  const listRef = useRef<HTMLDivElement>(null);
  const keyboardNav = useRef(false);

  useEffect(() => {
    const t = setTimeout(() => {
      const next = q.trim();
      if (next !== debounced) {
        setDebounced(next);
        setSearching(next !== '');
      }
    }, 250);
    return () => clearTimeout(t);
  }, [q, debounced]);

  useEffect(() => {
    const query = debounced;
    if (!query) return;
    let alive = true;
    api
      .searchArticles(query, 10)
      .then((rows) => {
        if (!alive) return;
        setSearchError(false);
        if (!rows) {
          const lower = query.toLowerCase();
          setResults(
            useAppStore
              .getState()
              .entries.filter(
                (a) =>
                  a.title.toLowerCase().includes(lower) ||
                  a.snippet.toLowerCase().includes(lower),
              )
              .slice(0, 10),
          );
          return;
        }
        setResults(rows.map(articleRowToEntry));
      })
      .catch(() => {
        if (!alive) return;
        setSearchError(true);
        setResults([]);
      })
      .finally(() => {
        if (alive) setSearching(false);
      });
    return () => {
      alive = false;
    };
  }, [debounced, searchNonce]);

  const resultsEffective = debounced ? results : EMPTY_RESULTS;
  const searchingEffective = debounced !== '' && searching;
  const searchErrorEffective = debounced ? searchError : false;
  const retrySearch = () => {
    if (!debounced) return;
    setSearchError(false);
    setSearching(true);
    setSearchNonce((nonce) => nonce + 1);
  };

  const items = useMemo<PaletteItem[]>(() => {
    const s = useAppStore.getState();
    const query = q.trim().toLowerCase();
    const out: PaletteItem[] = [];

    const commands: { label: string; hint: string; run: () => void }[] = [
      { label: refreshAllLabel(syncMode), hint: '', run: () => s.triggerManualSync() },
      { label: '将当前列表全部标为已读', hint: '', run: () => s.markCurrentViewAllRead() },
      { label: '切换 未读/全部 筛选', hint: '', run: () => s.toggleTimelineFilter() },
      {
        label: '切换深色 / 浅色模式',
        hint: '',
        run: () => {
          const dark = s.settings.themeMode === 'light';
          s.updateSettings({ themeMode: dark ? 'dark' : 'light' });
        },
      },
      { label: '添加订阅源…', hint: '', run: () => s.openAddFeedModal('') },
      { label: '新建分类…', hint: '', run: () => s.openNewCategoryModal() },
      { label: '打开设置…', hint: 'Ctrl+,', run: () => s.openSettings() },
      { label: 'AI 服务设置…', hint: '', run: () => s.openSettingsTab('ai') },
    ];
    for (const c of commands) {
      if (query && !c.label.toLowerCase().includes(query)) continue;
      out.push({ id: `cmd-${c.label}`, group: 'command', label: c.label, hint: c.hint, run: c.run });
    }

    const feedMatches = [...feedIndex.values()]
      .filter(
        ({ feed }) =>
          !query ||
          feed.name.toLowerCase().includes(query) ||
          feed.url.toLowerCase().includes(query),
      )
      .slice(0, 8);
    for (const { feed } of feedMatches) {
      out.push({
        id: `feed-${feed.id}`,
        group: 'feed',
        label: feed.name,
        hint: hostOf(feed.url),
        run: () => {
          useAppStore.getState().selectFeed(feed.id);
        },
      });
    }

    if (query) {
      for (const a of resultsEffective) {
        out.push({
          id: `art-${a.id}`,
          group: 'article',
          label: a.title,
          hint: (sourceIndex.get(a.feedId) ?? feedIndex.get(a.feedId))?.feed.name ?? '',
          run: () => {
            const st = useAppStore.getState();
            for (const step of anchorScopeNav(st)) {
              if (step.action === 'selectFeed') st.selectFeed(step.arg ?? 'all');
              else if (step.action === 'selectView') st.selectView('all');
              else st.toggleTimelineFilter();
            }
            void st.anchorToArticle(a.id);
          },
        });
      }
    }
    return out;
  }, [q, feedIndex, sourceIndex, resultsEffective, syncMode]);

  const [prevKey, setPrevKey] = useState({ debounced, itemsLength: 0 });
  if (prevKey.debounced !== debounced || prevKey.itemsLength !== items.length) {
    setCursor(0);
    setPrevKey({ debounced, itemsLength: items.length });
  }

  useEffect(() => {
    if (listRef.current) listRef.current.scrollTop = 0;
  }, [q]);

  useEffect(() => {
    if (!keyboardNav.current) return;
    keyboardNav.current = false;
    listRef.current
      ?.querySelector<HTMLElement>(`[data-cp-index="${cursor}"]`)
      ?.scrollIntoView({ block: 'nearest' });
  }, [cursor]);

  const runItem = (it: PaletteItem | undefined) => {
    if (!it) return;
    it.run();
    onClose();
  };

  const onInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (items.length === 0) return;
      keyboardNav.current = true;
      setCursor((c) =>
        e.key === 'ArrowDown'
          ? (c + 1) % items.length
          : (c - 1 + items.length) % items.length,
      );
    } else if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
      e.preventDefault();
      runItem(items[cursor]);
    }
  };

  let flat = -1;
  const renderGroup = (group: PaletteItem['group'], title: string) => {
    const list = items.filter((i) => i.group === group);
    if (list.length === 0) return null;
    return (
      <div key={group} role="group" aria-label={title}>
        <div className={styles['cp-group-title']} aria-hidden="true">{title}</div>
        {list.map((it) => {
          flat++;
          const idx = flat;
          return (
            <div
              key={it.id}
              data-cp-index={idx}
              className={`${styles['cp-item']} ${cursor === idx ? styles['active'] : ''}`}
              role="option"
              aria-selected={idx === cursor}
              onMouseEnter={() => setCursor(idx)}
              onClick={() => runItem(it)}
            >
              <span className={styles['cp-ico']}>
                {group === 'command' ? <Icons.spark /> : group === 'feed' ? <Icons.rss /> : <Icons.article />}
              </span>
              <span className={styles['cp-label']}>{it.label}</span>
              {it.hint && <span className={styles['cp-hint']}>{it.hint}</span>}
            </div>
          );
        })}
      </div>
    );
  };

  return (
    <>
      <div className={styles['search-modal-header']}>
        <Icons.search />
        <input
          type="text"
          aria-label="全局搜索"
          data-modal-autofocus
          placeholder="搜索文章、订阅源，或运行命令…"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={onInputKeyDown}
          className={styles['search-modal-input']}
        />
        <span className={ctrl['kbd-tag']} style={{ marginLeft: 0 }}>Esc</span>
      </div>
      {searchErrorVisible(debounced, searchError) && (
        <div className={styles['search-error-state']} role="alert">
          <span>本地搜索失败</span>
          <button className={ctrl['toggle-action-btn']} aria-label="重试本地搜索" onClick={retrySearch}>
            重试
          </button>
        </div>
      )}
      <div className={styles['cp-list']} ref={listRef} role="listbox">
        {items.length === 0 ? (
          searchErrorEffective ? null : (
            <div className={styles['search-empty']}>{searchingEffective ? '搜索中…' : '没有匹配结果'}</div>
          )
        ) : (
          <>
            {renderGroup('command', '操作')}
            {renderGroup('feed', '订阅源')}
            {renderGroup('article', '文章')}
          </>
        )}
      </div>
      <div className={styles['cp-footer']}>
        <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
        <span><kbd>⏎</kbd> 打开</span>
        <span><kbd>Esc</kbd> 关闭</span>
        <div style={{ flex: 1 }} />
      </div>
    </>
  );
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}
