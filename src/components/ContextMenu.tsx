import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import { useShallow } from 'zustand/react/shallow';
import { selectArticleBody, selectReaderFulltextAction, useAppStore } from '../store';
import { Icons } from './icons';
import { openExternalWithFeedback } from '../lib/external';
import { refreshAllLabel } from '../lib/copyPolicy';
import { ContextMenu as UiContextMenu, type ContextMenuItem } from '../ui';

/* ============================================================
   全局右键菜单 —— 替换 WebView2 默认右键菜单（Copy/Cut/Paste/Select All）
   按右键目标上下文（article / feed / reader / 全局）生成菜单项，
   交互原语、Portal、焦点归还与 Escape 栈统一收口于 src/ui/ContextMenu。
   ============================================================ */

interface MenuItem {
  id: string;
  label: string;
  icon?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

type MenuEntry = MenuItem | { id: string; fulltextArticleId: string };

export function ContextMenuHost() {
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[]; session: number } | null>(null);
  const contextMenuOpen = useAppStore((s) => s.contextMenuOpen);
  const fulltextArticleId = menu?.items.find((it) => 'fulltextArticleId' in it)?.fulltextArticleId;
  // 全文请求可在菜单打开期间完成；只更新该项，不重建菜单或重置焦点。
  const fulltextAction = useAppStore(
    useShallow((s) =>
      fulltextArticleId && s.activeArticleId === fulltextArticleId
        ? selectReaderFulltextAction(selectArticleBody(s, fulltextArticleId), s).action
        : null,
    ),
  );

  const close = useCallback(() => {
    useAppStore.setState({ contextMenuOpen: false });
    setMenu(null);
  }, []);

  /* 全局 contextmenu：禁用默认菜单 + 按目标构建自定义菜单 */
  useEffect(() => {
    const onCtx = (e: MouseEvent) => {
      const items = buildMenuFor(e.target as HTMLElement);
      e.preventDefault();
      e.stopPropagation();
      if (items.length === 0) {
        useAppStore.setState({ contextMenuOpen: false });
        setMenu(null);
        return;
      }
      useAppStore.setState({ contextMenuOpen: true });
      setMenu((prev) => ({ x: e.clientX, y: e.clientY, items, session: (prev?.session ?? 0) + 1 }));
    };
    document.addEventListener('contextmenu', onCtx, true);
    return () => {
      document.removeEventListener('contextmenu', onCtx, true);
      useAppStore.setState({ contextMenuOpen: false });
    };
  }, []);

  const resolvedItems = useMemo<ContextMenuItem[]>(() => {
    if (!menu) return [];
    const out: ContextMenuItem[] = [];
    for (const entry of menu.items) {
      if ('fulltextArticleId' in entry) {
        if (!fulltextAction) continue;
        out.push({
          id: entry.id,
          label: fulltextAction.label,
          icon: <Icons.doc />,
          disabled: fulltextAction.disabled,
          onSelect: () => useAppStore.getState().toggleReaderFulltext(),
        });
      } else {
        out.push({
          id: entry.id,
          label: entry.label,
          icon: entry.icon,
          disabled: entry.disabled,
          destructive: entry.danger,
          onSelect: entry.onSelect,
        });
      }
    }
    return out;
  }, [menu, fulltextAction]);

  return (
    <UiContextMenu
      open={contextMenuOpen && menu !== null}
      x={menu?.x ?? 0}
      y={menu?.y ?? 0}
      items={resolvedItems}
      onClose={close}
      sessionKey={menu?.session}
      ariaLabel="快捷操作"
      className="ctx-menu"
    />
  );
}

/* ============================================================
   菜单构建：根据右键目标类型生成菜单项
   ============================================================ */

function buildMenuFor(target: HTMLElement): MenuEntry[] {
  const st = useAppStore.getState();
  const el = target.closest<HTMLElement>('[data-ctx]');
  const ctx = el?.getAttribute('data-ctx');

  switch (ctx) {
    case 'article': {
      const id = el!.getAttribute('data-id') ?? '';
      const art = st.entries.find((a) => a.id === id);
      if (!art) return [];
      return [
        {
          id: 'article-star',
          label: art.isStarred ? '取消收藏' : '收藏',
          icon: art.isStarred ? <Icons.starFilled /> : <Icons.star />,
          onSelect: () => st.toggleEntryFlag(id, 'isStarred'),
        },
        {
          id: 'article-read',
          label: art.isRead ? '标为未读' : '标为已读',
          icon: art.isRead ? <Icons.unreadDot /> : <Icons.check />,
          onSelect: () => st.toggleEntryFlag(id, 'isRead'),
        },
        ...(art.url
          ? [
              {
                id: 'article-open',
                label: '查看原文',
                icon: <Icons.externalLink />,
                onSelect: () => {
                  void openExternalWithFeedback(art.url);
                },
              },
              {
                id: 'article-copy',
                label: '复制链接',
                icon: <Icons.copy />,
                onSelect: () => {
                  void copyText(art.url!);
                },
              },
            ]
          : []),
      ];
    }

    case 'feed': {
      const feedId = el!.getAttribute('data-id') ?? '';
      const catId = el!.getAttribute('data-cat') ?? '';
      return [
        {
          id: 'feed-refresh',
          label: '刷新此源',
          icon: <Icons.refresh />,
          onSelect: () => st.refreshOneFeed(feedId),
        },
        {
          id: 'feed-edit',
          label: '编辑订阅源',
          icon: <Icons.edit />,
          onSelect: () => st.openEditFeedModal(feedId),
        },
        {
          id: 'feed-delete',
          label: '删除订阅源',
          icon: <Icons.trash />,
          danger: true,
          onSelect: () => st.deleteFeed(catId, feedId),
        },
      ];
    }

    case 'reader': {
      const items: MenuEntry[] = [];
      const sel = window.getSelection()?.toString() ?? '';
      if (sel) {
        items.push({
          id: 'reader-copy-sel',
          label: '复制',
          icon: <Icons.copy />,
          onSelect: () => {
            void copyText(sel);
          },
        });
      }
      const art = st.activeArticleId ? st.entries.find((a) => a.id === st.activeArticleId) : null;
      if (art) {
        items.push({
          id: 'reader-star',
          label: art.isStarred ? '取消收藏' : '收藏',
          icon: art.isStarred ? <Icons.starFilled /> : <Icons.star />,
          onSelect: () => st.toggleCurrentStar(),
        });
        items.push({
          id: 'reader-read',
          label: art.isRead ? '标为未读' : '标为已读',
          icon: art.isRead ? <Icons.unreadDot /> : <Icons.check />,
          onSelect: () => st.toggleCurrentReadStatus(),
        });
        items.push({ id: 'reader-fulltext', fulltextArticleId: art.id });
        items.push({
          id: 'reader-translate',
          label: st.isShowingTranslatedProse ? '显示原文' : '翻译',
          icon: <Icons.globe />,
          onSelect: () => st.toggleReaderTranslation(),
        });
        items.push({
          id: 'reader-summary',
          label: '摘要',
          icon: <Icons.spark />,
          onSelect: () => st.triggerReaderSummary(),
        });
        if (art.url) {
          items.push({
            id: 'reader-copy-link',
            label: '复制链接',
            icon: <Icons.copy />,
            onSelect: () => {
              void copyText(art.url!);
            },
          });
        }
      }
      return items;
    }

    default: {
      return [
        {
          id: 'global-add-feed',
          label: '添加订阅源',
          icon: <Icons.plus />,
          onSelect: () => st.openAddFeedModal(''),
        },
        {
          id: 'global-refresh',
          label: refreshAllLabel(st.settings.syncMode),
          icon: <Icons.refresh />,
          onSelect: () => st.triggerManualSync(),
        },
        {
          id: 'global-search',
          label: '搜索',
          icon: <Icons.search />,
          onSelect: () => st.openSearch(),
        },
        {
          id: 'global-settings',
          label: '设置',
          icon: <Icons.settings />,
          onSelect: () => st.openSettings(),
        },
      ];
    }
  }
}

async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    useAppStore.getState().showToast('已复制到剪贴板');
  } catch {
    try {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
      useAppStore.getState().showToast('已复制到剪贴板');
    } catch {
      useAppStore.getState().showToast('复制失败');
    }
  }
}
