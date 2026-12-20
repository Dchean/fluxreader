// 关闭态浮层输入不得抢焦点（真实组件回归）。
//
// 2.0 架构中 Modal 默认在关闭态直接卸载（不挂载关闭态 DOM），
// 打开后由共享 useFocusTrap 按 data-modal-autofocus 移入焦点，关闭后再卸载。

import assert from 'node:assert/strict';
import { componentTest, mount, flush, resetStore, useAppStore } from './harness.mjs';

componentTest('搜索浮层关闭态不挂载且不抢焦，打开后持焦，关闭后卸载', { timeout: 20000 }, async () => {
  resetStore();
  const { createElement } = await import('react');
  const { SearchModal } = await import('../../src/components/Overlays.tsx');
  await mount(createElement(SearchModal));
  await flush(2);

  assert.equal(document.querySelector('.search-modal-input'), null, '关闭态不挂载搜索输入');

  useAppStore.getState().openSearch();
  await flush(2);
  const opened = document.querySelector('.search-modal-input');
  assert.ok(opened, '打开后搜索 input 应存在');
  assert.equal(document.activeElement, opened, '打开后搜索 input 应持焦');

  useAppStore.getState().closeSearch();
  await flush(2);
  assert.equal(document.querySelector('.search-modal-input'), null, '关闭后搜索输入已卸载');
});

componentTest('重命名分类弹窗关闭态不挂载且不抢焦，打开后持焦，关闭后卸载', { timeout: 20000 }, async () => {
  resetStore({
    categories: [{
      id: 'c1', name: '测试分类', collapsed: false, settingsCollapsed: false,
      layout: 'article', summaryMode: 'off', translateMode: 'off', feeds: [],
    }],
    renameCatTargetId: 'c1',
  });
  const { createElement } = await import('react');
  const { RenameCategoryModal } = await import('../../src/components/Overlays.tsx');
  await mount(createElement(RenameCategoryModal));
  await flush(2);

  assert.equal(document.querySelector('.mini-dialog input'), null, '关闭态不挂载重命名输入');

  useAppStore.getState().openRenameCatModal('c1');
  await flush(2);
  const opened = document.querySelector('.mini-dialog input');
  assert.ok(opened, '打开后重命名 input 应存在');
  assert.equal(document.activeElement, opened, '打开后重命名 input 应持焦');

  useAppStore.getState().closeMiniModal('renameCat');
  await flush(2);
  assert.equal(document.querySelector('.mini-dialog input'), null, '关闭后重命名输入已卸载');
});
