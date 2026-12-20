import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { componentTest, flush, mount, setOffsetSize } from './harness.mjs';

componentTest('CSS Modules 加载器提供类名身份映射与普通 CSS 空模块', async () => {
  const { default: classes } = await import('../../src/ui/controls.module.css');
  const { default: plainCss } = await import('../../src/styles/tokens.css');
  assert.equal(classes.button, 'button');
  assert.equal(classes.iconButton, 'iconButton');
  assert.deepEqual(plainCss, {});
});

componentTest('UI 表单控件保留状态、ARIA、测试属性与分段键盘导航', async () => {
  const React = await import('react');
  const { Button, Dropdown, IconButton, Input, Slider, Switch, Textarea, SegmentedControl } = await import('../../src/ui/index.ts');
  const changed = [];
  const entry = await mount(React.createElement('div', null,
    React.createElement(Button, { loading: true, variant: 'primary', 'data-testid': 'save' }, 'Save'),
    React.createElement(IconButton, { 'aria-label': 'Refresh articles', 'data-testid': 'refresh' }, 'Refresh'),
    React.createElement(Input, { 'aria-label': 'Feed name', invalid: true, 'data-testid': 'name' }),
    React.createElement(Textarea, { 'aria-label': 'Notes', 'data-testid': 'notes' }),
    React.createElement(Dropdown, {
      ariaLabel: 'Layout',
      value: 'article',
      onChange: (v) => changed.push(v),
      'data-testid': 'layout-dropdown',
      options: [
        { value: 'article', label: 'Article' },
        { value: 'remote', label: 'Remote', disabled: true },
        { value: 'social', label: 'Social' },
      ],
    }),
    React.createElement(Switch, { defaultChecked: false, 'aria-label': 'Enable sync', 'data-testid': 'sync' }),
    React.createElement(Slider, { defaultValue: 20, min: 0, max: 100, 'aria-label': 'Volume', onValueChange: value => changed.push(value) }),
    React.createElement(SegmentedControl, {
      options: [{ value: 'all', label: 'All' }, { value: 'unread', label: 'Unread' }],
      value: 'all', onValueChange: value => changed.push(value), 'data-testid': 'filters',
    }),
  ));
  const save = entry.container.querySelector('[data-testid="save"]');
  assert.equal(save.disabled, true);
  assert.equal(save.getAttribute('aria-busy'), 'true');
  assert.equal(save.className, 'button');
  assert.equal(entry.container.querySelector('[data-testid="refresh"]').getAttribute('aria-label'), 'Refresh articles');
  assert.equal(entry.container.querySelector('[data-testid="name"]').getAttribute('aria-invalid'), 'true');
  assert.ok(entry.container.querySelector('textarea[aria-label="Notes"]'));
  const combo = entry.container.querySelector('[data-testid="layout-dropdown"] [role="combobox"]');
  assert.equal(combo.getAttribute('aria-label'), 'Layout');
  await React.act(async () => { combo.click(); });
  const options = [...document.body.querySelectorAll('[data-dropdown-menu] [role="option"]')];
  assert.equal(options.length, 3);
  assert.equal(options[1].getAttribute('aria-disabled'), 'true');
  await React.act(async () => {
    combo.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
  });
  assert.equal(combo.getAttribute('aria-activedescendant'), options[2].id, '键盘下移跳过 disabled 选项');
  await React.act(async () => {
    combo.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
  });
  assert.deepEqual(changed, ['social']);
  changed.length = 0;

  const toggle = entry.container.querySelector('[data-testid="sync"]');
  assert.equal(toggle.getAttribute('role'), 'switch');
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  await React.act(async () => { toggle.click(); });
  assert.equal(toggle.getAttribute('aria-checked'), 'true');

  const choices = [...entry.container.querySelectorAll('[role="radio"]')];
  assert.equal(choices[0].tabIndex, 0);
  assert.equal(choices[1].tabIndex, -1);
  choices[0].focus();
  await React.act(async () => {
    choices[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }));
  });
  assert.equal(document.activeElement, choices[1]);
  assert.deepEqual(changed, ['unread']);

  const slider = entry.container.querySelector('input[type="range"]');
  await React.act(async () => {
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set.call(slider, '35');
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  assert.deepEqual(changed, ['unread', 35]);
});

componentTest('Badge、StatusPill、SettingRow、图标与展示原语保留语义属性', async () => {
  const React = await import('react');
  const { Badge, Card, EmptyState, ErrorBanner, IconCheck, SettingRow, StatusPill, Tooltip } = await import('../../src/ui/index.ts');
  const entry = await mount(React.createElement('div', null,
    React.createElement(Badge, { variant: 'local', 'data-testid': 'local' }, '仅本地'),
    React.createElement(StatusPill, { status: 'success', 'data-testid': 'status' }, 'Saved'),
    React.createElement(SettingRow, { title: 'Theme', htmlFor: 'theme', description: 'Choose a palette', 'data-testid': 'theme-row' },
      React.createElement('select', { id: 'theme', 'aria-label': 'Theme' })),
    React.createElement(IconCheck, { size: 18, 'data-testid': 'check-icon' }),
    React.createElement(Card, { 'data-testid': 'card' }, 'Card content'),
    React.createElement(EmptyState, { title: 'No feeds', description: 'Add a feed to begin.', 'data-testid': 'empty' }),
    React.createElement(ErrorBanner, { title: 'Unable to save', 'data-testid': 'error' }),
    React.createElement(Tooltip, { content: 'Extra information', 'data-testid': 'help' }, 'Help'),
  ));
  assert.equal(entry.container.querySelector('[data-testid="local"]').getAttribute('data-variant'), 'local');
  assert.equal(entry.container.querySelector('[data-testid="status"]').getAttribute('role'), 'status');
  assert.equal(entry.container.querySelector('label[for="theme"]').textContent, 'Theme');
  assert.equal(entry.container.querySelector('[data-testid="theme-row"]').getAttribute('role'), 'group');
  assert.equal(
    entry.container.querySelector('[data-testid="theme-row"]').getAttribute('aria-labelledby'),
    entry.container.querySelector('label[for="theme"]').id,
  );
  assert.equal(entry.container.querySelector('[data-testid="check-icon"]').getAttribute('aria-hidden'), 'true');
  assert.ok(entry.container.querySelector('[data-testid="card"]'));
  assert.ok(entry.container.querySelector('[data-testid="empty"] h2'));
  assert.equal(entry.container.querySelector('[data-testid="error"]').getAttribute('role'), 'alert');
  assert.equal(entry.container.querySelector('[data-testid="help"]').getAttribute('aria-describedby'),
    entry.container.querySelector('[role="tooltip"]').id);
});

componentTest('Modal 与 ConfirmDialog 支持焦点循环、Escape、焦点还原与确认操作', async () => {
  const React = await import('react');
  const { useState } = React;
  const { Button, ConfirmDialog, Modal } = await import('../../src/ui/index.ts');
  let confirmed = false;
  const modalCloseEvents = [];
  function ModalDemo() {
    const [open, setOpen] = useState(false);
    return React.createElement('div', null,
      React.createElement(Button, { onClick: () => setOpen(true), 'data-testid': 'open-modal' }, 'Open'),
      React.createElement(Modal, { open, title: 'Preferences', onClose: () => { modalCloseEvents.push(true); setOpen(false); }, 'data-testid': 'preferences' },
        React.createElement(Button, { 'data-testid': 'modal-action' }, 'Apply')),
    );
  }
  const entry = await mount(React.createElement(ModalDemo));
  const trigger = entry.container.querySelector('[data-testid="open-modal"]');
  trigger.focus();
  await React.act(async () => { trigger.click(); });
  await flush(1);
  const dialog = document.body.querySelector('[data-testid="preferences"]');
  assert.equal(dialog.getAttribute('role'), 'dialog');
  assert.equal(dialog.getAttribute('aria-modal'), 'true');
  assert.equal(document.activeElement, dialog);
  const action = dialog.querySelector('[data-testid="modal-action"]');
  let tab;
  await React.act(async () => {
    action.focus();
    tab = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    action.dispatchEvent(tab);
  });
  assert.equal(tab.defaultPrevented, true);
  assert.equal(document.activeElement, dialog.querySelector('button[aria-label="Close dialog"]'));
  for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
    const composingEscape = new KeyboardEvent('keydown', {
      key: 'Escape', bubbles: true, cancelable: true, ...init,
    });
    await React.act(async () => { action.dispatchEvent(composingEscape); });
    assert.equal(composingEscape.defaultPrevented, false);
    assert.ok(document.body.querySelector('[data-testid="preferences"]'));
  }
  await React.act(async () => {
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  });
  await flush(1);
  assert.equal(modalCloseEvents.length, 1);
  assert.equal(document.body.querySelector('[data-testid="preferences"]'), null);
  assert.equal(document.activeElement, trigger);

  await mount(React.createElement(ConfirmDialog, {
    open: true, title: 'Delete feed?', description: 'This removes this feed.',
    confirmLabel: 'Delete', onClose() {}, onConfirm() { confirmed = true; }, 'data-testid': 'delete-feed',
  }));
  await flush(1);
  assert.equal(document.body.querySelector('[data-testid="delete-feed"]').getAttribute('aria-modal'), 'true');
  document.body.querySelector('[data-testid="delete-feed"] .confirmContent button:last-child').click();
  assert.equal(confirmed, true);
});

componentTest('ContextMenu 支持方向键、Escape、视口夹取与显式虚拟行高度', async () => {
  const React = await import('react');
  const { useState } = React;
  const { ContextMenu } = await import('../../src/ui/index.ts');
  const closeEvents = [];
  function MenuDemo() {
    const [point, setPoint] = useState({ x: -10, y: -20 });
    return React.createElement('div', null,
      React.createElement('button', { onClick: () => setPoint({ x: 5000, y: 5000 }), 'data-testid': 'move-menu' }, 'Move menu'),
      React.createElement(ContextMenu, { open: true, ...point, items: [
        { id: 'edit', label: 'Edit', onSelect() {} },
        { id: 'delete', label: 'Delete', onSelect() {} },
      ], onClose() { closeEvents.push(true); }, 'data-testid': 'actions' }),
    );
  }
  const entry = await mount(React.createElement(MenuDemo));
  const menu = document.body.querySelector('[data-testid="actions"]');
  assert.equal(menu.getAttribute('role'), 'menu');
  assert.equal(menu.style.left, '0px');
  assert.equal(menu.style.top, '0px');
  const items = [...menu.querySelectorAll('[role="menuitem"]')];
  assert.equal(document.activeElement, items[0]);
  await React.act(async () => {
    items[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
  });
  assert.equal(document.activeElement, items[1]);
  setOffsetSize(menu, 200, 120);
  await React.act(async () => { entry.container.querySelector('[data-testid="move-menu"]').click(); });
  assert.equal(menu.style.left, String(window.innerWidth - 200) + 'px');
  assert.equal(menu.style.top, String(window.innerHeight - 120) + 'px');

  const timelineItem = document.createElement('div');
  timelineItem.dataset.virtualItem = 'timeline';
  const galleryItem = document.createElement('div');
  galleryItem.dataset.virtualItem = 'gallery';
  assert.equal(timelineItem.offsetHeight, 160);
  assert.equal(galleryItem.offsetHeight, 260);
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  assert.equal(closeEvents.length, 1);
});

componentTest('ContextMenu 外部收起、顶层 Escape 判序、IME 守卫与危险项语义', async () => {
  const React = await import('react');
  const { useState } = React;
  const { ContextMenu, Modal } = await import('../../src/ui/index.ts');
  const menuStyles = readFileSync(new URL('../../src/ui/primitives.module.css', import.meta.url), 'utf8');
  const menuCloseEvents = [];
  const modalCloseEvents = [];
  function NestedMenuDemo() {
    const [menuOpen, setMenuOpen] = useState(false);
    const [modalOpen, setModalOpen] = useState(true);
    return React.createElement(Modal, {
      open: modalOpen, title: 'Actions', onClose() { modalCloseEvents.push(true); setModalOpen(false); },
      'data-testid': 'parent-modal',
    },
    React.createElement('button', { 'data-testid': 'outside-menu' }, 'Outside menu'),
    React.createElement('button', { 'data-testid': 'open-menu', onClick: () => setMenuOpen(true) }, 'Open menu'),
    React.createElement(ContextMenu, {
      open: menuOpen, x: 20, y: 20, 'data-testid': 'nested-menu',
      items: [
        { id: 'edit', label: 'Edit', onSelect() {} },
        { id: 'delete', label: 'Delete', destructive: true, onSelect() {} },
      ],
      onClose() { menuCloseEvents.push(true); setMenuOpen(false); },
    }));
  }

  await mount(React.createElement(NestedMenuDemo));
  assert.ok(document.body.querySelector('[data-testid="parent-modal"]'));
  assert.equal(document.body.querySelector('[data-testid="nested-menu"]'), null);
  await React.act(async () => { document.body.querySelector('[data-testid="open-menu"]').click(); });
  let menu = document.body.querySelector('[data-testid="nested-menu"]');
  const destructiveItem = menu.querySelector('[data-testid="delete"]')
    ?? menu.querySelectorAll('[role="menuitem"]')[1];
  assert.equal(destructiveItem.getAttribute('data-destructive'), 'true');
  assert.match(menuStyles, /\.menuItem\[data-destructive="true"\]/);

  await React.act(async () => {
    document.body.querySelector('[data-testid="outside-menu"]').dispatchEvent(
      new MouseEvent('pointerdown', { bubbles: true, cancelable: true }),
    );
  });
  assert.equal(document.body.querySelector('[data-testid="nested-menu"]'), null);
  assert.equal(menuCloseEvents.length, 1);
  assert.ok(document.body.querySelector('[data-testid="parent-modal"]'));

  await React.act(async () => { document.body.querySelector('[data-testid="open-menu"]').click(); });
  menu = document.body.querySelector('[data-testid="nested-menu"]');
  const editItem = menu.querySelector('[role="menuitem"]');

  for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
    const composingEscape = new KeyboardEvent('keydown', {
      key: 'Escape', bubbles: true, cancelable: true, ...init,
    });
    await React.act(async () => { editItem.dispatchEvent(composingEscape); });
    assert.equal(composingEscape.defaultPrevented, false);
    assert.ok(document.body.querySelector('[data-testid="nested-menu"]'));
    assert.ok(document.body.querySelector('[data-testid="parent-modal"]'));
  }

  await React.act(async () => { document.body.querySelector('[data-testid="outside-menu"]').focus(); });
  assert.equal(document.activeElement, document.body.querySelector('[data-testid="outside-menu"]'));
  const escape = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
  await React.act(async () => { document.activeElement.dispatchEvent(escape); });
  assert.equal(escape.defaultPrevented, true);
  assert.equal(menuCloseEvents.length, 2);
  assert.equal(modalCloseEvents.length, 0);
  assert.equal(document.body.querySelector('[data-testid="nested-menu"]'), null);
  assert.ok(document.body.querySelector('[data-testid="parent-modal"]'));
  await React.act(async () => {
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  });
  assert.equal(modalCloseEvents.length, 1);
  assert.equal(document.body.querySelector('[data-testid="parent-modal"]'), null);
});

componentTest('Modal 与 ContextMenu 同帧打开时按层级优先关闭 ContextMenu', async () => {
  const React = await import('react');
  const { useState } = React;
  const { Modal, ContextMenu } = await import('../../src/ui/index.ts');
  const closed = [];
  function SameFrameDemo() {
    const [modalOpen, setModalOpen] = useState(true);
    const [menuOpen, setMenuOpen] = useState(true);
    return React.createElement(Modal, {
      open: modalOpen,
      title: 'Actions',
      onClose() { closed.push('modal'); setModalOpen(false); },
      'data-testid': 'same-frame-modal',
    }, React.createElement(ContextMenu, {
      open: menuOpen,
      x: 20,
      y: 20,
      items: [{ id: 'inspect', label: 'Inspect', onSelect() {} }],
      onClose() { closed.push('menu'); setMenuOpen(false); },
      'data-testid': 'same-frame-menu',
    }));
  }
  await mount(React.createElement(SameFrameDemo));

  const modal = document.body.querySelector('[data-testid="same-frame-modal"]');
  const menu = document.body.querySelector('[data-testid="same-frame-menu"]');
  assert.ok(modal);
  assert.ok(menu);

  const escape = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
  await React.act(async () => { document.activeElement.dispatchEvent(escape); });

  assert.equal(escape.defaultPrevented, true);
  assert.deepEqual(closed, ['menu']);
  assert.ok(document.body.querySelector('[data-testid="same-frame-modal"]'));
  assert.equal(document.body.querySelector('[data-testid="same-frame-menu"]'), null);

  const secondEscape = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
  await React.act(async () => { document.activeElement.dispatchEvent(secondEscape); });
  assert.deepEqual(closed, ['menu', 'modal']);
});

componentTest('Modal 防拖出误关、keepMounted 保活、SettingRow→Switch 自动命名与 ContextMenu 异步不抢焦', async () => {
  const React = await import('react');
  const { useState } = React;
  const { Modal, SettingRow, Switch, ContextMenu, hasOpenOverlay } = await import('../../src/ui/index.ts');

  const modalCloses = [];
  function DragAndKeepMountedDemo() {
    const [open, setOpen] = useState(true);
    const [count, setCount] = useState(0);
    return React.createElement('div', null,
      React.createElement('button', { 'data-testid': 'reopen', onClick: () => setOpen(true) }, 'Reopen'),
      React.createElement(Modal, {
        open,
        keepMounted: true,
        title: 'KeepMounted',
        onClose: () => { modalCloses.push(true); setOpen(false); },
        'data-testid': 'km-modal',
      },
      React.createElement(SettingRow, { title: '自动刷新' },
        React.createElement(Switch, { 'data-testid': 'inherited-switch' })),
      React.createElement('button', { 'data-testid': 'inc', onClick: () => setCount((c) => c + 1) }, `Count:${count}`)),
    );
  }

  const entry = await mount(React.createElement(DragAndKeepMountedDemo));
  assert.equal(hasOpenOverlay(), true);
  assert.equal(document.body.querySelector('[data-testid="inherited-switch"]').getAttribute('aria-label'), '自动刷新');

  const backdrop = document.body.querySelector('[data-testid="km-modal-backdrop"]');
  const incBtn = document.body.querySelector('[data-testid="inc"]');
  await React.act(async () => { incBtn.click(); });
  assert.equal(incBtn.textContent, 'Count:1');

  // 拖出防误关：在面板内 mousedown，在遮罩上 click → 不关闭
  await React.act(async () => {
    incBtn.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }));
    backdrop.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  });
  assert.equal(modalCloses.length, 0, '从面板内拖出到遮罩松手不得关闭弹窗');

  // 正常点击遮罩 → 关闭但 keepMounted 保活状态且带 inert
  await React.act(async () => { backdrop.click(); });
  assert.equal(modalCloses.length, 1);
  assert.equal(hasOpenOverlay(), false);
  assert.equal(backdrop.getAttribute('data-open'), 'false');
  assert.equal(backdrop.getAttribute('data-overlay-open'), null);
  assert.equal(backdrop.hasAttribute('inert'), true);
  await React.act(async () => { entry.container.querySelector('[data-testid="reopen"]').click(); });
  assert.equal(document.body.querySelector('[data-testid="inc"]').textContent, 'Count:1');

  // ContextMenu 异步更新 items 不扯回焦点，且 onClose 先于 onSelect 执行
  const order = [];
  function AsyncMenuDemo() {
    const [label, setLabel] = useState('提取全文');
    return React.createElement('div', null,
      React.createElement('button', { 'data-testid': 'update-item', onClick: () => setLabel('RSS 原文') }, 'Update'),
      React.createElement(ContextMenu, {
        open: true,
        x: 10,
        y: 10,
        items: [
          { id: 'a', label: '第一项', onSelect: () => order.push('select-a') },
          { id: 'b', label, onSelect: () => order.push('select-b') },
        ],
        onClose: () => order.push('close'),
        'data-testid': 'async-menu',
      }),
    );
  }
  const menuEntry = await mount(React.createElement(AsyncMenuDemo));
  const menuItems = () => [...document.body.querySelectorAll('[data-testid="async-menu"] [role="menuitem"]')];
  await React.act(async () => {
    menuItems()[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
  });
  assert.equal(document.activeElement, menuItems()[1]);
  await React.act(async () => { menuEntry.container.querySelector('[data-testid="update-item"]').click(); });
  assert.equal(menuItems()[1].textContent, 'RSS 原文');
  assert.equal(document.activeElement, menuItems()[1], '异步更新菜单项不得把焦点扯回首项');
  await React.act(async () => { menuItems()[1].click(); });
  assert.deepEqual(order, ['close', 'select-b'], 'onClose 必须先于 onSelect 触发');
});
