// R4b 新功能真实挂载回归：
// 1. 「仅本地」行内 Badge 跨 5 布局可见性（syncConnected && feed.remoteId != null && entry.remoteId == null）；
// 2. 空资料库 4 路启动引导（添加 RSS / 导入 OPML 触发 recapture / 连接同步 / 恢复便携备份）；
// 3. EditFeedModal 单源 fetchPolicy（纯本地源禁用 remote + 提示；远端源仅改 fetchPolicy 仍发 update_feed）；
// 4. SettingsModal 6 段架构（6 导航项、阅读与外观合并、数据与关于收口备份/清理/快照/快捷键、同步页无清理）。

import assert from 'node:assert/strict';
import {
  componentTest, mount, unmount, flush, waitFor, resetStore, useAppStore,
} from './harness.mjs';
import {
  installBackend, seedFromRows, mkRow, setPlan, invokeCalls, clearInvokeCalls,
} from './fixtures.mjs';

const LAYOUT_FEEDS = [
  ['article', 10],
  ['social', 11],
  ['image', 12],
  ['podcast', 13],
  ['notification', 14],
];

componentTest('R4b-1：仅本地 Badge 仅在「已连接同步 + 远端源 + 无 entry.remoteId」时在五布局可见', { timeout: 40000 }, async () => {
  installBackend();
  const { createElement, act } = await import('react');
  const { Timeline } = await import('../../src/components/Timeline.tsx');
  const { isEntryLocalOnly } = await import('../../src/components/timeline/cardHelpers.ts');

  assert.equal(isEntryLocalOnly(true, 42, null), true);
  assert.equal(isEntryLocalOnly(true, 42, undefined), true);
  assert.equal(isEntryLocalOnly(true, 42, 9001), false);
  assert.equal(isEntryLocalOnly(true, null, null), false);
  assert.equal(isEntryLocalOnly(false, 42, null), false);

  for (const [layout, feedNum] of LAYOUT_FEEDS) {
    const feedKey = String(feedNum);
    resetStore();
    const row = mkRow({
      id: 700 + feedNum,
      feedId: feedNum,
      title: `Local-${layout}`,
      publishedAt: '2026-10-01T10:00:00Z',
      imageUrl: layout === 'image' ? 'https://img.example/1.jpg' : null,
      enclosureUrl: layout === 'podcast' ? 'https://audio.example/1.mp3' : null,
      enclosureMime: layout === 'podcast' ? 'audio/mpeg' : null,
      durationSec: layout === 'podcast' ? 120 : null,
    });
    seedFromRows([row], { layout });

    // 给当前布局源补 remoteId=42（分别保留 feedIndex 与 sourceIndex 原条目结构），entry remoteId=null，且 syncConnected=true
    const setFeedRemoteId = (remoteId) => {
      const st = useAppStore.getState();
      const nextFeedIndex = new Map(st.feedIndex);
      const fb = nextFeedIndex.get(feedKey);
      if (fb) nextFeedIndex.set(feedKey, { ...fb, feed: { ...fb.feed, remoteId } });
      const nextSourceIndex = new Map(st.sourceIndex);
      const sb = nextSourceIndex.get(feedKey);
      if (sb) nextSourceIndex.set(feedKey, { ...sb, feed: { ...sb.feed, remoteId } });
      return { feedIndex: nextFeedIndex, sourceIndex: nextSourceIndex };
    };
    useAppStore.setState({
      syncConnected: true,
      ...setFeedRemoteId(42),
      entries: useAppStore.getState().entries.map((e) => ({ ...e, remoteId: null })),
    });

    const entry = await mount(createElement(Timeline));
    await flush(3);

    const badge = entry.container.querySelector('[data-testid="local-only-badge"]');
    assert.ok(badge, `${layout} 布局应渲染「仅本地」badge`);
    assert.equal(badge.textContent?.trim(), '仅本地', `${layout} badge 文案应为「仅本地」`);

    // 反例 A：断开同步后消失
    await act(async () => { useAppStore.setState({ syncConnected: false }); });
    await flush(2);
    assert.equal(entry.container.querySelector('[data-testid="local-only-badge"]'), null, `${layout} 未连接同步时不显示仅本地 badge`);

    // 反例 B：远端条目（entry.remoteId != null）不显示
    await act(async () => {
      useAppStore.setState({
        syncConnected: true,
        entries: useAppStore.getState().entries.map((e) => ({ ...e, remoteId: 9001 })),
      });
    });
    await flush(2);
    assert.equal(entry.container.querySelector('[data-testid="local-only-badge"]'), null, `${layout} 已有 entry.remoteId 时不显示仅本地 badge`);

    // 反例 C：纯本地源（feed.remoteId == null）不显示
    await act(async () => {
      useAppStore.setState({
        ...setFeedRemoteId(null),
        entries: useAppStore.getState().entries.map((e) => ({ ...e, remoteId: null })),
      });
    });
    await flush(2);
    assert.equal(entry.container.querySelector('[data-testid="local-only-badge"]'), null, `${layout} 纯本地源不显示仅本地 badge`);

    await unmount(entry);
  }
});

componentTest('R4b-2：空资料库 4 路启动引导（仅无任何订阅源时出现，四按钮各触发对应入口）', { timeout: 40000 }, async () => {
  installBackend();
  clearInvokeCalls();
  resetStore();
  useAppStore.setState({
    dataMode: 'tauri',
    categories: [],
    feedIndex: new Map(),
    entries: [],
    articlesLoading: false,
    backendReloadsInFlight: 0,
    articlesExhausted: true,
  });

  let reloadOpts = null;
  let portableChooseArgs = null;
  const origReload = useAppStore.getState().reloadFromBackend;
  const origChoose = useAppStore.getState().choosePortableBackup;
  useAppStore.setState({
    reloadFromBackend: async (opts) => { reloadOpts = opts; },
    choosePortableBackup: async (confirm) => { portableChooseArgs = confirm; },
  });

  setPlan({
    opml_import: () => Promise.resolve({ imported: 2, skipped: 0 }),
  });

  const { createElement, act } = await import('react');
  const { Timeline } = await import('../../src/components/Timeline.tsx');
  const entry = await mount(createElement(Timeline));
  await flush(2);

  try {
    const guide = entry.container.querySelector('[data-testid="empty-library-guide"]');
    assert.ok(guide, '无订阅源且非加载态时应渲染 4 路空库引导');
    const buttons = [...guide.querySelectorAll('button')];
    assert.equal(buttons.length, 4, '空库引导应有 4 个动作按钮');

    // ① 添加 RSS 订阅
    const addBtn = buttons.find((b) => b.textContent?.includes('添加 RSS 订阅'));
    await act(async () => { addBtn.click(); });
    assert.equal(useAppStore.getState().addFeedModalOpen, true, '点击「添加 RSS 订阅」应打开 AddFeedModal');

    // ② 导入 OPML → import_opml + reloadFromBackend({ recapture: true })
    const fileInput = guide.querySelector('input[type="file"]');
    assert.ok(fileInput, '应包含隐藏 OPML 文件输入');
    const fakeFile = {
      name: 'feeds.opml',
      text: async () => '<opml version="2.0"><body></body></opml>',
    };
    await act(async () => {
      Object.defineProperty(fileInput, 'files', { value: [fakeFile], configurable: true });
      fileInput.dispatchEvent(new window.Event('change', { bubbles: true }));
    });
    await waitFor(() => reloadOpts !== null, { label: 'OPML 导入后触发 reloadFromBackend' });
    assert.ok(invokeCalls.some((c) => c.cmd === 'opml_import'), '应调用 opml_import IPC');
    assert.deepEqual(reloadOpts, { recapture: true }, 'OPML 导入后必须以 recapture: true 重载');

    // ③ 连接同步服务
    const syncBtn = buttons.find((b) => b.textContent?.includes('连接同步服务'));
    await act(async () => { syncBtn.click(); });
    assert.equal(useAppStore.getState().settingsOpen, true);
    assert.equal(useAppStore.getState().settingsTab, 'sync', '点击「连接同步服务」应打开设置同步页');

    // ④ 恢复便携备份（Tauri 态）
    const restoreBtn = buttons.find((b) => b.textContent?.includes('恢复便携备份'));
    await act(async () => { restoreBtn.click(); });
    assert.equal(useAppStore.getState().settingsTab, 'about', 'Tauri 态点击「恢复便携备份」应切到数据与关于页');
    assert.equal(portableChooseArgs, false, '应调用 choosePortableBackup(false)');

    // ④ 恢复便携备份（浏览器演示态）
    const savedTauri = globalThis.window.__TAURI_INTERNALS__;
    delete globalThis.window.__TAURI_INTERNALS__;
    useAppStore.setState({ toasts: [], settingsOpen: false, settingsTab: 'general' });
    try {
      await act(async () => { restoreBtn.click(); });
      assert.ok(
        useAppStore.getState().toasts.some((t) => t.text.includes('演示模式不支持恢复便携备份')),
        '浏览器演示态点击「恢复便携备份」应提示不支持',
      );
      assert.equal(useAppStore.getState().settingsOpen, false, '演示态不打开设置页');
    } finally {
      globalThis.window.__TAURI_INTERNALS__ = savedTauri;
    }

    // 有订阅源时不再渲染 4 路空库引导
    await act(async () => {
      useAppStore.setState({
        categories: [{
          id: '1', name: '技术', collapsed: false, settingsCollapsed: false, layout: 'article',
          feeds: [{
            id: '10', name: '源A', url: 'https://a.example/rss', favicon: '',
            layout: 'inherit', summaryMode: 'inherit', translateMode: 'inherit',
          }],
        }],
      });
    });
    await flush(2);
    assert.equal(entry.container.querySelector('[data-testid="empty-library-guide"]'), null, '存在订阅源后不显示空库引导');
  } finally {
    useAppStore.setState({ reloadFromBackend: origReload, choosePortableBackup: origChoose });
  }
});

componentTest('R4b-3：EditFeedModal 单源 fetchPolicy（纯本地禁用 remote；远端仅改 fetchPolicy 仍落库）', { timeout: 40000 }, async () => {
  installBackend();
  clearInvokeCalls();
  resetStore();
  seedFromRows([mkRow({ id: 801, feedId: 10, title: 'F1', publishedAt: '2026-10-01T10:00:00Z' })], { layout: 'article' });
  setPlan({
    update_feed: () => Promise.resolve(null),
  });

  const { createElement, act } = await import('react');
  const { EditFeedModal } = await import('../../src/components/overlays/FeedModals.tsx');

  // 场景 A：纯本地源（remoteId: null）→ remote 禁用 + 提示文案
  {
    const st = useAppStore.getState();
    const binding = st.feedIndex.get('10');
    const nextMap = new Map(st.feedIndex);
    nextMap.set('10', { ...binding, feed: { ...binding.feed, remoteId: null, fetchPolicy: 'inherit' } });
    useAppStore.setState({
      dataMode: 'tauri',
      feedIndex: nextMap,
      editFeedModalOpen: true,
      editFeedTargetId: '10',
    });
    const entry = await mount(createElement(EditFeedModal));
    await flush(2);

    assert.ok(
      document.body.textContent.includes('纯本地源未绑定同步账户，不可选择「仅跟随远端同步」'),
      '纯本地源应展示不可选仅远端提示',
    );
    const trigger = document.body.querySelector('[role="combobox"][aria-label="抓取策略"]');
    assert.ok(trigger, '应渲染抓取策略下拉框');
    await act(async () => { trigger.click(); });
    await flush(1);
    const remoteOption = [...document.body.querySelectorAll('[data-dropdown-menu] [role="option"]')]
      .find((el) => el.textContent?.includes('仅跟随远端同步'));
    assert.ok(remoteOption, '下拉中应含「仅跟随远端同步」选项');
    assert.equal(remoteOption.getAttribute('aria-disabled'), 'true', '纯本地源的「仅跟随远端同步」必须 disabled');
    await unmount(entry);
  }

  // 场景 B：远端源（remoteId: 42）→ 仅改 fetchPolicy='remote' 点击保存，必须调用 update_feed
  {
    clearInvokeCalls();
    const st = useAppStore.getState();
    const binding = st.feedIndex.get('10');
    const nextMap = new Map(st.feedIndex);
    nextMap.set('10', { ...binding, feed: { ...binding.feed, remoteId: 42, fetchPolicy: 'inherit' } });
    useAppStore.setState({
      dataMode: 'tauri',
      feedIndex: nextMap,
      editFeedModalOpen: true,
      editFeedTargetId: '10',
    });
    const entry = await mount(createElement(EditFeedModal));
    await flush(2);

    assert.ok(
      !document.body.textContent.includes('纯本地源未绑定同步账户'),
      '远端源不应显示纯本地限制提示',
    );
    const trigger = document.body.querySelector('[role="combobox"][aria-label="抓取策略"]');
    await act(async () => { trigger.click(); });
    await flush(1);
    const remoteOption = [...document.body.querySelectorAll('[data-dropdown-menu] [role="option"]')]
      .find((el) => el.textContent?.includes('仅跟随远端同步'));
    assert.ok(remoteOption);
    assert.notEqual(remoteOption.getAttribute('aria-disabled'), 'true', '远端源应可选「仅跟随远端同步」');
    await act(async () => { remoteOption.click(); });
    await flush(1);

    const saveBtn = [...document.body.querySelectorAll('button')].find((b) => b.textContent?.trim() === '保存');
    assert.ok(saveBtn, '应有保存按钮');
    await act(async () => { saveBtn.click(); });
    await waitFor(
      () => invokeCalls.some((c) => c.cmd === 'update_feed'),
      { label: '仅修改 fetchPolicy 仍须发出 update_feed IPC' },
    );
    const call = invokeCalls.find((c) => c.cmd === 'update_feed');
    assert.equal(call.args.id, 10);
    assert.equal(call.args.fetchPolicy, 'remote', 'update_feed 必须携带 fetchPolicy: remote');
    await unmount(entry);
  }
});

componentTest('R4b-4：SettingsModal 六段架构（6 导航、阅读与外观合并、数据与关于收口、同步页无清理）', { timeout: 40000 }, async () => {
  installBackend();
  resetStore();
  useAppStore.setState({ dataMode: 'tauri', settingsOpen: true, settingsTab: 'reading' });

  const { createElement, act } = await import('react');
  const { SettingsModal } = await import('../../src/components/SettingsModal.tsx');
  const entry = await mount(createElement(SettingsModal));
  await flush(2);

  const navBtns = [...document.body.querySelectorAll('.settings-nav-item')];
  assert.equal(navBtns.length, 6, '设置弹窗侧栏应精确为 6 段');

  // reading 页同时包含外观与正文排版
  const bodyTextReading = document.body.querySelector('.settings-content-pane')?.textContent ?? '';
  assert.ok(bodyTextReading.includes('主题模式'), '阅读与外观页应包含外观设置');
  assert.ok(bodyTextReading.includes('正文字体') && bodyTextReading.includes('字号'), '阅读与外观页应包含正文排版设置');

  // 切到 about 页：包含版本、便携备份、缓存清理、故障恢复折叠块、快捷键
  await act(async () => { useAppStore.setState({ settingsTab: 'about' }); });
  await flush(2);
  const bodyTextAbout = document.body.querySelector('.settings-content-pane')?.textContent ?? '';
  assert.ok(bodyTextAbout.includes('客户端版本'), '数据与关于页应含客户端版本');
  assert.ok(bodyTextAbout.includes('便携备份'), '数据与关于页应含便携备份');
  assert.ok(bodyTextAbout.includes('清理正文缓存') || bodyTextAbout.includes('清理已读缓存') || bodyTextAbout.includes('缓存清理'), '数据与关于页应含缓存清理');
  assert.ok(document.body.querySelector('.settings-content-pane details'), '数据与关于页应将本机故障恢复收纳在 <details> 中');
  assert.ok(bodyTextAbout.includes('Ctrl+K'), '数据与关于页应含快捷键表');

  // 切到 sync 页：不含缓存清理
  await act(async () => { useAppStore.setState({ settingsTab: 'sync' }); });
  await flush(2);
  const bodyTextSync = document.body.querySelector('.settings-content-pane')?.textContent ?? '';
  assert.ok(!bodyTextSync.includes('清理已读缓存') && !bodyTextSync.includes('清理正文缓存'), '同步页不再包含缓存清理区');

  await unmount(entry);
});
