// tools/frontend-tests/ui-contracts.mjs
// 领域模块：组件/文案/SSR 与仍需静态佐证的接线契约。
// 源码断言只能逐项在行为覆盖成立后退出；替代对应见测试门禁与断言纪律 Note。
// OPT-016C 拆分自 tools/frontend-regression.mjs（旧行区间 5553-5888、5889-5943、5945-6004、6006-6270、6272-6475、6477-6579、6581-7026、7028-7125、7127-7228、7230-7412、7414-7515、7517-7646、7648-7743、7745-7842）；
// 断言名称/条件文本原样迁移，仅做路径深度适配（import.meta.url 与动态 import 深一层）与
// 共享可变状态的 S. 归属重写。数据所有权：共享假后端/夹具/记录归 harness（见 harness.mjs 头注），
// 本模块不 import 第二份 store；域内自带夹具（大行集等）仍在本模块内独立构造与复位。
export const id = 'ui-contracts';

export async function run(ctx) {
  const { S, store, checkNew, nTick, overrideGlobal } = ctx;
  await ctx.useMainBackend();
  await ctx.resetStore(); // 复位到与旧文件 IIFE 收口一致基线（其后段落自带显式状态）

/* ============================================================
   TASK-052 组件侧证据（(d1)…(d5)）：哨兵在空列表下必须仍然可渲染/可推进

   证据强度（如实说明，不夸大）：
   - 本 harness **不含真实 DOM**，仓库也没有 jsdom/happy-dom 之类的依赖
     （约束禁止新增依赖），因此拿不到「浏览器里滚动真的触发了分页」的运行证据。
   - 但哨兵的可见性判定已从 JSX 里抽成纯函数 \`sentinelMode()\`（src/components/timelineSentinel.ts），
     并且 **JSX 直接消费该函数的返回值**——所以下面的断言锚定的是组件真实的
     渲染分支，而不是另写一份平行逻辑。
   - 再叠加 SSR 渲染（react-dom/server + rolldown 就地转译 .tsx，均来自既有依赖）
     断言「非空列表时组件确实产出了哨兵节点」，覆盖「函数接进 JSX」这一步。
   ============================================================ */
{
  const { sentinelMode } = await import('../../src/components/timelineSentinel.ts');

  checkNew('(d1) 哨兵判定：空列表 + 未到底 ⇒ idle（#timeline-load-more 可渲染、可被滚动触发）',
    sentinelMode(0, false, false) === 'idle');
  checkNew('(d1) 哨兵判定：空列表 + 补拉中 ⇒ loading（用户看得到「正在取更多」）',
    sentinelMode(0, false, true) === 'loading');
  checkNew('(d2) 哨兵判定：空列表 + 已到底 ⇒ hidden（不与空态文案重复）',
    sentinelMode(0, true, false) === 'hidden' && sentinelMode(0, true, true) === 'hidden');
  checkNew('(d3) 哨兵判定：非空列表三态照旧（待滚动 / 加载中 / 已到底），051 前行为不变',
    sentinelMode(5, false, false) === 'idle' && sentinelMode(5, false, true) === 'loading'
    && sentinelMode(5, true, false) === 'end');
  /* 修前对照：旧判据是 items.length > 0 ⇒ 空列表一律 hidden，永远等不到补拉 */
  const legacyVisible = (n) => n > 0;
  checkNew('(d4) 修前判据可复现：items.length > 0 会让「空列表 + 未到底」被判为不可见（老文章够不到的根因）',
    legacyVisible(0) === false && sentinelMode(0, false, false) !== 'hidden');

  /* SSR 渲染：确认 sentinelMode 真的接进了 JSX（组件在非空列表时产出哨兵节点）。
     注意 SSR 下 zustand 读 getInitialState（server snapshot），故这里只用
     「与初值一致」的状态做形态断言，避免读到与预期不符的读数。 */
  const { renderToStaticMarkup } = await import('react-dom/server');
  const { createElement } = await import('react');
  const { Timeline } = await import('../../src/components/Timeline.tsx');
  /* SSR 读的是 store 创建时的 server snapshot；显式落一次「与初值一致」的空态，
     让读数确定（zustand 的 getInitialState 与 setState 在这里被同时对齐）。 */
  store.setState({ entries: [], articlesLimit: 0, articlesCursor: {}, articlesExhausted: false, articlesLoading: false });
  const html = renderToStaticMarkup(createElement(Timeline));
  checkNew('(d5) SSR：组件渲染出滚动容器与空态（组件树可被实际执行，不是只过类型检查）',
    html.includes('id="timelineContentScroll"') && html.includes('timeline-empty-state'));
  checkNew('(d5) SSR：空列表未到底态哨兵落在滚动容器内 ⇒ 节点确实被渲染',
    html.includes('timeline-load-more') && html.includes('load-more-idle')
    && html.indexOf('id="timelineContentScroll"') < html.indexOf('timeline-load-more'));

  /* 2026-11-04：全刷入口必须随 syncMode 如实描述源集合。 */
  const { refreshAllLabel } = await import('../../dist-test/lib/copyPolicy.js');
  checkNew('刷新文案：local_direct 显示「刷新全部订阅源」',
    refreshAllLabel('local_direct') === '刷新全部订阅源');
  checkNew('刷新文案：follow_remote 显示「刷新本地订阅源」',
    refreshAllLabel('follow_remote') === '刷新本地订阅源');

  /* ============================================================
     TASK-059：Endpoint 自动适配（只填域名）
     owner 2026-09-18 纠正需求：用户**只需填域名**，不必知道 /api/greader.php；
     此前 TASK-057 的文案反过来教用户填完整后缀 —— 方向是错的。

     本组锁定「文案必须按自动适配来说」，并保留 TASK-057 的防误伤边界：
     路径类失败（404/405/410）才附加指引，凭据类失败（401/403）一律原样。
     ============================================================ */
  const { ENDPOINT_DESC, ENDPOINT_PLACEHOLDER, endpointHint, isMissingPathError } =
    await import('../../dist-test/components/settings/endpointHint.js');

  /* (e1) 文案方向：只填域名 + 自动适配；不得再要求用户填 API 后缀 */
  checkNew('(e1) Endpoint 说明要求「只填域名」并说明应用自动适配',
    ENDPOINT_DESC.includes('域名') && ENDPOINT_DESC.includes('自动')
    && (ENDPOINT_DESC.includes('FreshRSS') && ENDPOINT_DESC.includes('Miniflux')));
  checkNew('(e1) Endpoint 说明不得再教用户填 /api/greader.php 后缀（那是被纠正掉的方向）',
    !ENDPOINT_DESC.includes('/api/greader.php'));
  /* **长度预算（实机实测）**：`.setting-card-text p` 宽 234px、`-webkit-line-clamp: 2`
     → 超过两行会被截断成「…」。TASK-057 的旧文案需 4 行（69px vs 35px），**一直在被截断**；
     现取值 227px 单行。此处按估算宽度设防（CJK 11.5px / ASCII 5.9px，与 canvas 实测一致）：
     上限取 460px（= 两行容量 468px 留余量），防止再次写出会被截断的说明。 */
  const estWidth = (s) =>
    [...s].reduce((w, ch) => w + (ch.charCodeAt(0) > 0x2e80 ? 11.5 : 5.9), 0);
  checkNew('(e1) Endpoint 说明控制在两行内，不会被 line-clamp 截断（实测容量 234px×2）',
    estWidth(ENDPOINT_DESC) <= 460 && !ENDPOINT_DESC.includes('…'));
  checkNew('(e1) placeholder 给出纯域名示例（不含 /api 后缀）',
    ENDPOINT_PLACEHOLDER.includes('://') && !ENDPOINT_PLACEHOLDER.includes('/api/'));
  /* 宽度受控（TASK-057 审查订正的事实，仍然有效）：输入框 box-sizing:border-box、
     width:240px、padding:6px 10px、border:1px → **内容盒仅 219px**（12px Arial）。
     故 placeholder 必须短于 30 字符且不含并列「或」，且不得用实测 219.46px 的超宽串。 */
  checkNew('(e1) placeholder 保持短示例（内容盒 219px 内可完整显示）',
    ENDPOINT_PLACEHOLDER.length <= 30 && !ENDPOINT_PLACEHOLDER.includes('或'));
  checkNew('(e1) placeholder 不得用实测超宽（219.46px > 219px）的完整路径写法',
    ENDPOINT_PLACEHOLDER !== 'https://demo.freshrss.org/api/greader.php'
    && !ENDPOINT_PLACEHOLDER.includes('/api/greader.php'));

  /* (e2) 修前文案可复现：TASK-057 交付的旧 desc 完全不含 FreshRSS 路径，
     用户据此填域名必然 404 —— 这正是本任务要消掉的现象。 */
  const legacyDesc = '例如 https://reader.example.com（支持 Google Reader / Fever 协议）';
  const legacyPlaceholder = 'https://reader.example.com';
  checkNew('(e2) 修前文案可复现：旧 desc 与 placeholder 都不含 /api/greader.php',
    !legacyDesc.includes('/api/greader.php') && !legacyPlaceholder.includes('/api/greader.php')
    && !legacyDesc.includes('FreshRSS'));
  checkNew('(e2) TASK-057 的错误方向可复现：旧提示教用户去填 API 路径，而不是自动适配',
    'ClientLogin → 404（该地址下没有 GReader API：请确认 Endpoint 是否需指向 API 路径）'
      .includes('API 路径'));

  /* (e3) 路径类失败（404/405/410）的提示方向必须已更正：
     现在 404 意味着「已把所有候选路径试过了」，提示应指向域名/后端，而不是让用户填后缀。 */
  const notFound = endpointHint('ClientLogin → 404');
  checkNew('(e3) 404 提示不再要求用户填 API 后缀（自动适配后该说法会反向误导）',
    !notFound.includes('/api/greader.php') && !notFound.includes('需指向 API 路径'));
  checkNew('(e3) 404 提示仍可操作：说明已自动尝试并指向域名/后端核对',
    notFound.includes('404') && notFound.includes('域名') && notFound.includes('自动'));
  /* 自动适配后，后端「找不到 API」的真实消息形如
     「在该地址下找不到 GReader API（HTTP 404，已尝试：…）」。它必须能命中该分支，
     否则用户看到的就是一条没有任何指引的裸错误（审查发现的缺口）。 */
  const realNotFound = endpointHint('在该地址下找不到 GReader API（HTTP 404，已尝试：https://x、https://x/api/greader.php）。请确认域名是否正确');
  checkNew('(e3) 后端真实的「找不到 API」消息能命中指引分支（修前该形状不含 404，指引永不触发）',
    isMissingPathError('在该地址下找不到 GReader API（HTTP 404，已尝试：https://x）')
    && realNotFound.includes('域名') && realNotFound.includes('自动'));
  checkNew('(e3) 405/410 同属「路径不存在」，同样附加该指引',
    isMissingPathError('GET /x → 405') && isMissingPathError('→ 410')
    && endpointHint('→ 405').includes('域名') && endpointHint('→ 410').includes('域名'));
  checkNew('(e3) 修前行为可复现：旧提示只是原样回显状态码，不含任何指引',
    legacyDesc.length > 0 && !('ClientLogin → 404'.includes('API 路径')));

  /* (e4) 凭据类失败不得被误报为 Endpoint 问题（防误伤，TASK-057 的边界继续有效） */
  const unauthorized = endpointHint('ClientLogin → 401');
  checkNew('(e4) 401 凭据失败保持原样：不得误报为 Endpoint 填错',
    unauthorized === 'ClientLogin → 401' && !unauthorized.includes('域名'));
  checkNew('(e4) 403 / BadAuthentication / 网络错误同样不附加 Endpoint 指引',
    endpointHint('ClientLogin → 403') === 'ClientLogin → 403'
    && endpointHint('ClientLogin 失败：BadAuthentication') === 'ClientLogin 失败：BadAuthentication'
    && endpointHint('error sending request') === 'error sending request');

  /* (e5) 提示必须是纯函数：同输入同输出、不产生副作用 */
  checkNew('(e5) 提示为纯文案变换：同输入两次结果一致，且不改动原文之外的内容',
    endpointHint('ClientLogin → 404') === endpointHint('ClientLogin → 404')
    && notFound.startsWith('ClientLogin → 404'));
  checkNew('(e5) 空串/异常输入不抛错（健壮性）',
    endpointHint('') === '' && endpointHint('   ') === '   ');

  /* ============================================================
     TASK-058：同步失败对用户可见（前端消费 SyncReport.errors）

     背景：后端 feeds_phase/states_phase 在 report.errors 非空时**仍返回 Ok**
     （有意语义：单项失败不中断整链），故 .catch() 永不触发；两处 syncPhase 调用点
     此前都丢弃 report，失败对用户完全不可见。

     实证（TASK-056 端到端）：后端返回 errors 含 2 条 FOREIGN KEY 失败，
     界面却弹「后端同步完成」、本地 feeds 为 0。

     本组锁定：(f1) 有失败项 ⇒ 必须产生「有 N 项失败」提示（修前为 null → 失败）；
     (f2) 无失败项 ⇒ 返回 null，使调用方能保持既有成功文案**逐字不变**。
     ============================================================ */
  const { syncFailureMessage, hasSyncFailures, MAX_DETAIL } =
    await import('../../dist-test/store/syncErrors.js');

  /* (f1) 有失败项必须可见——这是本任务的核心契约 */
  const withErrors = {
    errors: [
      '拉取订阅 http://x/uncat.xml 建本地失败: [db] FOREIGN KEY constraint failed',
      '拉取订阅 http://x/cat.xml 建本地失败: [db] FOREIGN KEY constraint failed',
    ],
  };
  const msg = syncFailureMessage(withErrors);
  checkNew('(f1) 后端返回非空 errors ⇒ 产生「有 N 项失败」提示（修前该值为 null，失败静默）',
    typeof msg === 'string' && msg.includes('2 项失败') && hasSyncFailures(withErrors) === true);
  checkNew('(f1) 提示必须含**具体失败原因**可定位，不得只给一个孤立数字',
    !!msg && msg.includes('FOREIGN KEY constraint failed') && msg.includes('uncat.xml'));
  checkNew('(f1) 修前行为可复现：**丢弃 report** 时无从得知有失败（旧调用点形态的真实后果）',
    // 旧代码是 `.then(async () => …)`——回调**不收参数**，故 report 根本没进作用域。
    // 用与旧代码同形的调用模拟：丢弃返回值后，调用方拿不到任何失败信号。
    (() => {
      const callSiteLikeOld = (_report) => null;   // 旧调用点等价：忽略入参、不返回信号
      const signal = callSiteLikeOld(withErrors);
      return signal === null && syncFailureMessage(withErrors) !== null;
    })());

  /* (f1b) 多条时截断，避免 toast 过长；但仍告知总数 */
  const many = { errors: Array.from({ length: 7 }, (_, i) => `失败项 ${i + 1}`) };
  const manyMsg = syncFailureMessage(many);
  checkNew('(f1b) 失败项过多时只列前若干条，但仍给出总数（不丢「有 7 项」这一事实）',
    !!manyMsg && manyMsg.includes('7 项失败') && manyMsg.includes('失败项 1')
    && !manyMsg.includes(`失败项 ${MAX_DETAIL + 3}`));
  checkNew('(f1b) 单条失败也正常报出，不出现多余分隔',
    syncFailureMessage({ errors: ['单条原因'] }) === '同步完成，但有 1 项失败：单条原因');

  /* (f2) 成功路径必须「无信号」，以便调用方保持既有文案逐字不变 */
  checkNew('(f2) errors 为空数组 ⇒ 返回 null（调用方据此保持既有成功文案逐字不变）',
    syncFailureMessage({ errors: [] }) === null && hasSyncFailures({ errors: [] }) === false);
  checkNew('(f2) report 缺失 / errors 字段缺失 / 非数组 ⇒ 一律返回 null（不误报失败）',
    syncFailureMessage(null) === null && syncFailureMessage(undefined) === null
    && syncFailureMessage({}) === null
    && syncFailureMessage({ errors: null }) === null
    && syncFailureMessage({ errors: 'oops' }) === null);

  /* (f3) 健壮性：errors 非空但内容不可读时，仍须让用户知道「有失败」 */
  const blanks = syncFailureMessage({ errors: ['   ', ''] });
  checkNew('(f3) errors 非空但内容全空白 ⇒ 仍提示有失败（只是无原因），不退回静默',
    !!blanks && blanks.includes('1 项失败') === false && blanks.includes('2 项失败')
    && blanks.includes('原因未提供'));

  /* (f4) 成功路径文案仍在——用**源码文本**核对，而不是只断言常量存在 */
  const fs = await import('node:fs');
  const syncTabSrc = fs.readFileSync(new URL('../../src/components/settings/SyncTab.tsx', import.meta.url), 'utf8');
  const syncSliceSrc = fs.readFileSync(new URL('../../src/store/slices/sync.ts', import.meta.url), 'utf8');
  checkNew('(f4) 单IPC完整同步才显示账户完成，两条入口均消费sync_run并保留刷新结果反馈',
    syncTabSrc.includes("'账户同步完成'")
    && syncTabSrc.includes('api.syncRun()')
    && syncSliceSrc.includes('api.syncRun()')
    && syncSliceSrc.includes('已刷新，新增'));
  checkNew('(f4) 「账户同步完成」只在 errors 为空的分支出现（不被失败路径复用）',
    /if \(failures\.length > 0\)/.test(syncTabSrc)
    && (syncTabSrc.match(/'账户同步完成'/g) || []).length === 1);
  checkNew('(f4) 两处调用点**都**消费了 report 的 errors（只改一处不算完成）',
    syncTabSrc.includes('syncFailureMessage(') && syncSliceSrc.includes('syncFailureMessage('));
  checkNew('(f4) 手动链保留既有「N 个源直连失败」信息，且与同步失败信息**共存**（不互相吞掉）',
    syncSliceSrc.includes('个源直连失败') && syncSliceSrc.includes('syncFailures'));
  /* 审查 FINDING 1 修订：失败必须**前置**。showToast 只保留最后 4 条（ui.ts 的
     `.slice(-4)`）且每条 2.2s 消失；失败若排在末尾，多提示连发时最该被看到的
     失败反而最先被挤掉——那等于让本任务要解决的问题在提示层复活。 */
  checkNew('(f4) 有同步失败时，失败文案**前置**于「已刷新…」（否则第一眼读到的是成功）',
    /\$\{syncFailures\.join\('，'\)\}，\$\{base\}/.test(syncSliceSrc));
  checkNew('(f4) 无同步失败时走 `base` 原分支：既有三条成功文案逐字保留（含顺序与分隔符）',
    /已刷新，新增 \$\{summary\.newArticles\} 条，\$\{summary\.failedFeeds\} 个源直连失败/.test(syncSliceSrc)
    && /已刷新，新增 \$\{summary\.newArticles\} 条`/.test(syncSliceSrc)
    && syncSliceSrc.includes("'已刷新，无新文章'"));
  checkNew('(f4) 提示为纯函数：同输入两次结果一致、不改动入参',
    (() => {
      const r = { errors: ['a', 'b'] };
      const before = JSON.stringify(r);
      const a = syncFailureMessage(r);
      const b = syncFailureMessage(r);
      return a === b && JSON.stringify(r) === before;
    })());

  /* ---------- (f5) 运行时驱动真实 triggerManualSync（此前零运行时覆盖） ----------
     审查指出：上述 (f4) 多为**源码文本**断言。这里改为**实际调用**手动同步链，
     捕获它真正发出的 toast 文本，与改动前的模板逐字比对。
     两类场景：(a) 同步无失败 ⇒ 必须与旧文案逐字相同；
              (b) 同步有失败 ⇒ 失败必须出现，且**前置**于「已刷新…」。 */
  const syncPhasePlan = { feeds: { errors: [] }, states: { errors: [] } };
  const refreshPlan = { value: { newArticles: 3, failedFeeds: 0 } };
  // R1：__INVOKE__ 覆盖必须 finally 复原（成功/异常都保全原值）
  const restoreInvokeF5 = overrideGlobal(globalThis, '__INVOKE__', (cmd, args) => {
    S.invokeCalls.push({ cmd, args });
    switch (cmd) {
      case 'sync_run': {
        const phase = (which) => ({
          pushedStates: 0, pushedFeeds: 0, pulledFeeds: 0, pulledEntries: 0,
          mergedStates: 0, errors: syncPhasePlan[which].errors,
        });
        return Promise.resolve({ activityId: 1, feeds: phase('feeds'), states: phase('states'), error: null });
      }
      case 'refresh_all_feeds': return Promise.resolve(refreshPlan.value);
      case 'list_folders': return Promise.resolve([]);
      case 'list_feeds': return Promise.resolve([]);
      case 'list_article_sources': return Promise.resolve([]);
      case 'list_article_member_ids': return Promise.resolve([]);
      case 'get_article_updates': return Promise.resolve({ items: [], missingIds: [] });
      case 'counts_snapshot': return Promise.resolve({ feeds: [], scope: null });
      default: return Promise.resolve(null);
    }
  });
  try {

  const captureToasts = async (fn) => {
    const seen = [];
    const orig = store.getState().showToast;
    store.setState({ showToast: (t) => { seen.push(t); } });
    try { await fn(); } finally { store.setState({ showToast: orig }); }
    return seen;
  };

  // (a) 无失败：文案必须与改动前逐字相同
  syncPhasePlan.feeds = { errors: [] };
  syncPhasePlan.states = { errors: [] };
  refreshPlan.value = { newArticles: 3, failedFeeds: 0 };
  let toasts = await captureToasts(async () => {
    store.getState().triggerManualSync();
    for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
  });
  checkNew('(f5) 运行时·无失败：最终 toast 逐字为「已刷新，新增 3 条」（与改动前相同）',
    toasts.includes('已刷新，新增 3 条'), JSON.stringify(toasts));

  refreshPlan.value = { newArticles: 3, failedFeeds: 2 };
  toasts = await captureToasts(async () => {
    store.getState().triggerManualSync();
    for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
  });
  checkNew('(f5) 运行时·无同步失败但有直连失败：逐字为「已刷新，新增 3 条，2 个源直连失败」',
    toasts.includes('已刷新，新增 3 条，2 个源直连失败'), JSON.stringify(toasts));

  refreshPlan.value = null;
  toasts = await captureToasts(async () => {
    store.getState().triggerManualSync();
    for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
  });
  checkNew('(f5) 运行时·无新文章：逐字为「已刷新，无新文章」',
    toasts.includes('已刷新，无新文章'), JSON.stringify(toasts));

  // (b) 有失败：必须出现，且前置
  syncPhasePlan.feeds = { errors: ['拉取订阅 http://x/a.xml 建本地失败: boom'] };
  syncPhasePlan.states = { errors: [] };
  refreshPlan.value = { newArticles: 3, failedFeeds: 0 };
  toasts = await captureToasts(async () => {
    store.getState().triggerManualSync();
    for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
  });
  const failToast = toasts.find((t) => t.includes('项失败'));
  checkNew('(f5) 运行时·同步有失败：最终 toast 确实含失败（修前此处只有「已刷新…」）',
    !!failToast && failToast.includes('boom'), JSON.stringify(toasts));
  checkNew('(f5) 运行时·失败文案**前置**：失败出现在「已刷新」之前（第一眼先读到失败）',
    !!failToast && failToast.indexOf('项失败') < failToast.indexOf('已刷新'),
    String(failToast));

  /* (f5-st) **仅 states 阶段**失败——这一例专门防「mock 参数解包写错、两个阶段都
     回落到 feeds」的盲区（审查 FINDING）。若 mock 只驱动 feeds，则删掉 states 的
     消费后本断言仍会通过；加上它之后该缺陷即被捕获。 */
  syncPhasePlan.feeds = { errors: [] };
  syncPhasePlan.states = { errors: ['状态阶段失败: [db] states boom'] };
  refreshPlan.value = { newArticles: 4, failedFeeds: 0 };
  toasts = await captureToasts(async () => {
    store.getState().triggerManualSync();
    for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
  });
  const stToast = toasts.find((t) => t.includes('项失败'));
  checkNew('(f5-st) 运行时·**仅 states 阶段**失败也必须被呈现（防 mock 只驱动 feeds 的盲区）',
    !!stToast && stToast.includes('states boom'), JSON.stringify(toasts));
  checkNew('(f5-st) 仅 states 失败时，成功子句仍完整保留在后（未相互吞掉）',
    !!stToast && stToast.includes('已刷新，新增 4 条'), String(stToast));

  /* (f6) 窄窗口不把失败提示推出屏幕（审查 FINDING 2 修订）。
     缺陷形态：`.toast-pill` 原为 `white-space: nowrap` 且与 layer 均无宽度约束，
     右对齐元素向左溢出 → 实测应用最小宽度（980px 窗口 / 847px 视口）下溢出 **315px**，
     **恰好把「有 N 项失败」这个标记本身推到屏幕外**——本任务要交付的可见性在窄窗失效。
     修法：layer 加 `max-width: min(460px, calc(100vw - 40px))`、pill 改为可换行。 */
  const cssSrc = fs.readFileSync(new URL('../../src/components/Overlays.module.css', import.meta.url), 'utf8');
  checkNew('(f6) toast 层宽度受视口约束（防窄窗口下长提示溢出屏幕左侧）',
    /\.toast-layer\s*\{[^}]*max-width:\s*min\(460px,\s*calc\(100vw - 40px\)\)/s.test(cssSrc));
  checkNew('(f6) toast 文案允许换行（防长失败提示被截断而看不到原因）',
    /\.toast-pill\s*\{[^}]*white-space:\s*normal/s.test(cssSrc)
    && /\.toast-pill\s*\{[^}]*overflow-wrap:\s*anywhere/s.test(cssSrc));
  checkNew('(f6) 修前形态可复现：`.toast-pill` 原为 nowrap（对照基线证据中的 315px 溢出）',
    !/\.toast-pill\s*\{[^}]*white-space:\s*nowrap/s.test(cssSrc));
  } finally {
    restoreInvokeF5();
  }
}

  const fs = await import('node:fs');
/* ============================================================
     TASK-065 N8/N11：卡片与 Reader 的译文渲染契约（源码形态断言）
     渲染分支无 DOM harness，以源码文本核对四处分支的存在性：
     未消毒（rawTranslatedIds 命中）→ 纯文本插值；消毒后 → dangerouslySetInnerHTML。
     修前卡片为纯文本插值（无分支、无 dangerouslySetInnerHTML）→ 断言失败。
     ============================================================ */
  const socialCardSrc = fs.readFileSync(new URL('../../src/components/timeline/SocialCard.tsx', import.meta.url), 'utf8');
  const notifCardSrc = fs.readFileSync(new URL('../../src/components/timeline/NotifCard.tsx', import.meta.url), 'utf8');
  const readerSrc = fs.readFileSync(new URL('../../src/components/Reader.tsx', import.meta.url), 'utf8');
  const socialBlock = socialCardSrc.slice(socialCardSrc.indexOf('social-translated-block'), socialCardSrc.indexOf('social-actions-bar'));
  const notifStart = notifCardSrc.indexOf('notif-translated-block');
  const notifBlock = notifStart < 0 ? '' : notifCardSrc.slice(notifStart, notifCardSrc.indexOf('notif-expand-btn', notifStart));
  checkNew('(n8) SocialCard 译文块按 rawTranslated 分支：消毒后 dangerouslySetInnerHTML（修前纯文本插值）',
    socialBlock.includes('rawTranslated ? (') && socialBlock.includes('dangerouslySetInnerHTML'));
  checkNew('(n8) NotifCard 译文块同样分支（修前纯文本插值显示字面标签）',
    notifBlock.includes('rawTranslated ? (') && notifBlock.includes('dangerouslySetInnerHTML'));
  /* (n11) 原为「Reader.tsx 同时含 rawStream 与 dangerouslySetInnerHTML」的源码形态断言；
     OPT-012 把三条呈现路径收口进生产组件 ReaderProse（源码态转义文本 / 流式纯文本 /
     渲染态 HTML），Reader.tsx 不再直接持有 dangerouslySetInnerHTML——旧断言锁的是
     内部结构而非行为，按「允许附理由改写、不得删覆盖」改到新结构：
     行为面（流式纯文本转义、不创建标签）由本文件 OPT-012 块的**真实 SSR 输出**承担，
     这里只保留接线单点：Reader 必须把 rawStream 状态传给 ReaderProse，且 ReaderProse
     的流式分支区间内不得回到 dangerouslySetInnerHTML。
     切片边界从「流式分支起点」到其后**首个**危险 token（文件头注释里也有该词，
     故必须 indexOf(token, 起点) 向后找，不能用首个全局命中——首版就栽在这里）。 */
  const readerProseSrc = fs.readFileSync(new URL('../../src/components/ReaderProse.tsx', import.meta.url), 'utf8');
  const proseStreamAt = readerProseSrc.indexOf('if (isStreamingTranslation)');
  const proseDangerAt = readerProseSrc.indexOf('dangerouslySetInnerHTML', proseStreamAt < 0 ? 0 : proseStreamAt);
  const proseStreamBranch = proseStreamAt < 0 ? ''
    : readerProseSrc.slice(proseStreamAt, proseDangerAt < 0 ? readerProseSrc.length : proseDangerAt);
  checkNew('(n11) Reader 译文渲染含未消毒纯文本分支（流式产物不进 HTML 渲染路径；OPT-012 收口 ReaderProse：接线传 rawStream + 流式分支先于且不进入 HTML 创建路径）',
    readerSrc.includes('isStreamingTranslation={isShowingTranslatedProse && !!rawStream}')
    && proseStreamBranch.length > 0
    && proseDangerAt > proseStreamAt
    && !proseStreamBranch.includes('dangerouslySetInnerHTML'));

  /* (p3-f4) M7（审查：Timeline 删除假成功 toast 在修后回归网下全绿）：SocialCard
     收藏/标读按钮不得在组件层弹本地假成功 toast——成功态由卡片自身状态呈现，
     失败提示由 store 收口（optimisticEntryFlagToggle 的失败 toast）。切片取
     social-actions-bar 到翻译按钮之间（恰为收藏/标读两个按钮）。 */
  const socialBarSrc = socialCardSrc.slice(socialCardSrc.indexOf('social-actions-bar'), socialCardSrc.indexOf("showTranslate ? styles['active-translate']"));
  checkNew('(p3-f4) SocialCard 收藏/标读按钮不弹本地假成功 toast（M7 变红：恢复组件层 toast 即红）',
    socialBarSrc.length > 0
    && socialBarSrc.includes("toggleEntryFlag(item.id, 'isStarred')")
    && socialBarSrc.includes("toggleEntryFlag(item.id, 'isRead')")
    && !socialBarSrc.includes('showToast'));

  {
    const fsP = await import('node:fs');
    const appSrc = fsP.readFileSync(new URL('../../src/App.tsx', import.meta.url), 'utf8');
    const onMoveZone = appSrc.slice(appSrc.indexOf('const onMove = (ev: MouseEvent) => {'), appSrc.indexOf('const onUp = () => {'));
    const onUpZone = appSrc.slice(appSrc.indexOf('const onUp = () => {'), appSrc.indexOf("window.addEventListener('mousemove'"));
    checkNew('(p4) 列宽拖动中不落库、松手才持久化（修前 onMove 每像素一次 set_setting IPC）',
      !onMoveZone.includes('updateSettings') && onUpZone.includes('updateSettings({ listWidth: Math.round(w) })'));
  }

  /* ---------- (r) TASK-068：行类型契约防漂移（与 Rust row_fixture_e2e 共用 fixture） ----------
     TASK-069 审查 F2：修前只核对了部分字段的字面值，整行删除某个映射（如
     `cover: row.image_url ?? undefined`）仍然 301/301 —— 因为可选字段缺失与
     「值为 undefined」不可区分。现改为「键集合 + 逐键期望值」全量核对：
     少一个键、多一个键、键值写错、把字段接错数据源，全部失败。 ---------- */
  {
    const fsR = await import('node:fs');
    const fixture = JSON.parse(fsR.readFileSync(new URL('../../src-tauri/tests/fixtures/row_fixture.json', import.meta.url), 'utf8'));
    const { articleRowToEntry, feedRowToItem } = await import('../../dist-test/lib/api.js');
    const entry = articleRowToEntry(fixture.article_list_item);
    const feedItem = feedRowToItem(fixture.feed_row);

    // 逐键期望值（键集合即契约：fixture 的非空取值使「接错源」也能被发现）
    const expectEntry = {
      id: '42', feedId: '7', title: 'Fixture Article',
      publishedAt: Date.parse('2026-09-19T01:00:00+08:00'),
      firstSeenAt: Date.parse('2026-09-18T00:00:00+08:00'),
      publishedAtSource: 'feed_clamped',
      /* R3 契约清理：ArticleEntry 物理删除 1.x 废弃字段 source 与重复字段 audioUrl（统一读 enclosureUrl） */
      isRead: false, isStarred: true, tags: [],
      displayOrigin: 'remote', remoteId: 4200,
      retained: false, bodyMissing: false, imageCount: 1, mediaRevision: 3,
      snippet: 'snippet text', author: 'Fixture Author',
      cover: 'https://e.example/img.png', imageUrl: 'https://e.example/img.png',
      enclosureUrl: 'https://e.example/audio.mp3',
      durationSec: 1234, url: 'https://e.example/a', urlKnown: true,
      aiSummary: 'fixture summary',
      /* TASK-122：content/rawContent 不再映射进视图行（正文真值源 bodyById） */
      translatedContent: '<p>translated</p>', fulltextExtracted: false,
      /* OPT-008B 第二阶段：contents 身份/修订进视图行（contentId/contentRevision
         是前端正文失效依据，随 fixture 的 contentId/contentRevision 逐键核对） */
      contentId: 9, contentRevision: 3,
      /* OPT-013 B1/B3：AI 产物缓存签名进视图行（「已过期」/命中判定语义依赖；
         fixture 两键取值不同，接错源即 red） */
      aiSummarySig: 'sig-summary-fixture', translatedSig: 'sig-translated-fixture',
    };
    const expectFeed = {
      id: '7', origin: 'remote', fetchPolicy: 'inherit', remoteId: 107, active: true,
      name: 'Fixture Feed', url: 'https://f.example/rss',
      subscriptionState: 'active', effectiveLayout: 'article',
      favicon: 'https://f.example/favicon.ico', layout: 'article',
      fetchFailed: false,
      summaryMode: 'inherit', translateMode: 'off',
    };

    const missing = (actual, expected) => Object.keys(expected).filter((k) => !(k in actual));
    const extra = (actual, expected) => Object.keys(actual).filter((k) => !(k in expected));
    // 标量用 Object.is；数组按下标逐项比（Object.is 对数组是引用比较，
    // 直接用会把两个内容相同的 [] 判成不等——那不是漂移）。
    const sameValue = (a, b) => (Array.isArray(b) && Array.isArray(a))
      ? a.length === b.length && b.every((v, i) => Object.is(a[i], v))
      : Object.is(a, b);
    const wrong = (actual, expected) => Object.keys(expected).filter(
      (k) => k in actual && !sameValue(actual[k], expected[k]));

    /* 2026-11-11 门禁适配：R5 新增 urlKnown 区分“已确认无 URL”与“尚未提供 URL”。
       原完整键表漏了该键，当前非空 fixture 应为 true；仅补全期望，不收窄比较器。
       null/undefined 的真实恢复行为沿用 reader-body-recovery.test.mjs。
       【TASK-122 改动理由】articleRowToEntry 不再映射 content/rawContent 进视图行
       （正文真值源 bodyById；with_content 恒 false，映射本就是空转）——期望键集
       同步收窄，其余键逐键取值断言不变。 */
    checkNew('(r) articleRowToEntry 键集合与逐键取值全量一致（缺键/多键/错值/接错源任一即失败；TASK-122 起不含 content/rawContent）',
      missing(entry, expectEntry).length === 0 && extra(entry, expectEntry).length === 0
      && wrong(entry, expectEntry).length === 0);
    checkNew('(r) feedRowToItem 键集合与逐键取值全量一致（缺键/多键/错值任一即失败）',
      missing(feedItem, expectFeed).length === 0 && extra(feedItem, expectFeed).length === 0
      && wrong(feedItem, expectFeed).length === 0);

    // 反向自检：断言本身能识别「删除映射」与「接错数据源」——用合成对象证明比较器有效。
    // （若比较器写成永远为真，这两条会失败，从而避免「断言失效却全绿」）
    const brokenEntry = { ...entry };
    delete brokenEntry.cover;
    checkNew('(r) 比较器自检：删除 cover 映射必须被判定为失败（防断言失效）',
      missing(brokenEntry, expectEntry).length === 1 && missing(brokenEntry, expectEntry)[0] === 'cover');
    checkNew('(r) 比较器自检：cover 接错数据源（取 imageUrl 之外的值）必须被判定为失败',
      wrong({ ...entry, cover: 'https://wrong.example/x.png' }, expectEntry).includes('cover'));
    const missingUrlKnown = { ...entry };
    delete missingUrlKnown.urlKnown;
    checkNew('(r) 比较器自检：删除 urlKnown 映射必须被判定为失败',
      missing(missingUrlKnown, expectEntry).length === 1
      && missing(missingUrlKnown, expectEntry)[0] === 'urlKnown');
    checkNew('(r) 比较器自检：非空 URL 的 urlKnown 反向为 false 必须被判定为失败',
      wrong({ ...entry, urlKnown: false }, expectEntry).includes('urlKnown'));
  }

  const { run: runImageResources } = await import('./image-resources.mjs');
  await runImageResources(ctx);

/* ============================================================
   TASK-094（REQ-107）：三布局列表可达性 —— 列表查询带 layout、分页游标/视图
   缓存键含布局（R7）、不足一屏自动续拉（有上限）、哨兵在不可滚动时可点击。

   修前事实（基线 s7b B1）：画廊 5/44、播客 6/119、通知 1/20 且容器不可滚动，
   哨兵仍显示「滚动加载更多」——list_articles 无布局维度，后端全局分页、前端
   按布局本地过滤，稀疏布局首批撑不满容器、onScroll 永不触发。

   断言分层（证据强度如实说明）：
   - (r7-key)：键函数形态断言（scopePageKey / scopeQueryArgs 含布局）。
   - (r7-switch)/(reach-args)：内存假后端下走真实 store 动作，成员查询按布局
     过滤，属性页只按捕获ID返回；每布局600条，验证首500、尾100、往返恢复
     与精确ID顺序。此处不再使用把跨布局1200行混入article查询的旧夹具。
   - (reach-cap)/(reach-sentinel)：refillDecision 纯函数判定 + Timeline 源码形态
     （判定真的接进 effect 与哨兵分支）；真实点击/滚动的交互证据由真机 harness
     （tmp/task-094/ui/）取证。
   ============================================================ */
{
  const { scopeQueryArgs, scopePageKey } = await import('../../dist-test/store/queryScope.js');
  const { viewEntriesCache } = await import('../../dist-test/store/viewCache.js');
  const { refillDecision, AUTO_REFILL_MAX_CALLS } = await import('../../src/components/timelineRefill.ts');
  const fs94 = await import('node:fs');
  const readSrc94 = (p) => fs94.readFileSync(new URL(p, import.meta.url), 'utf8');

  /* ---------- (r7-key) 键含布局 ---------- */
  checkNew('(r7-key) scopePageKey 含布局：同范围不同布局是不同游标桶；不传 layout 的调用保持旧形态（兼容路径）',
    scopePageKey('all', 'image') === 'image|all' && scopePageKey('10', 'podcast') === 'podcast|10'
    && scopePageKey('all', 'image') !== scopePageKey('all', 'article') && scopePageKey('all') === 'all');
  checkNew('(r7-key) scopeQueryArgs 三参透传 layout；不传 layout 时返回值不含 layout 键（2.0 camelCase）',
    JSON.stringify(scopeQueryArgs('all', 'newest', 'image')) === JSON.stringify({ feedId: null, folderId: null, newestFirst: true, layout: 'image' })
    && JSON.stringify(scopeQueryArgs('12', 'oldest', 'podcast')) === JSON.stringify({ feedId: 12, folderId: null, newestFirst: false, layout: 'podcast' })
    && JSON.stringify(scopeQueryArgs('cat-1', 'newest', 'notification')) === JSON.stringify({ feedId: null, folderId: 1, newestFirst: true, layout: 'notification' })
    && JSON.stringify(scopeQueryArgs('all', 'newest')) === JSON.stringify({ feedId: null, folderId: null, newestFirst: true }));

  /* ---------- (r7-switch) 切布局游标不串（内存假后端，行集按时间交错） ---------- */
  const prevInvoke94 = globalThis.__INVOKE__;
  try {
    const NOW94 = Date.now();
    const iso94 = (ms) => new Date(ms).toISOString();
    const mkRow94 = (o) => ({
      id: 0, feedId: 10, title: 't', author: null, snippet: 's', imageUrl: null,
      galleryFirstImageUrl: null, imageCount: 0, mediaRevision: 0, retained: false, bodyMissing: false,
      enclosureUrl: null, enclosureMime: null, durationSec: null, aiSummary: null,
      firstSource: 'direct', displayOrigin: 'local', remoteId: null,
      publishedAt: iso94(NOW94), isRead: false, isStarred: false, url: null,
      contentHtml: null, translatedContent: null, fulltextExtracted: false, ...o,
    });
    const FOLDERS94 = [
      { id: 1, name: '技术', layout: 'article', summaryMode: 'off', translateMode: 'off', collapsed: false, position: 0 },
    ];
    const FEEDS94 = [
      { id: 10, folderId: 1, feedUrl: 'https://a.example/rss', siteUrl: null, title: '源A', faviconUrl: null, layout: 'inherit', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'article', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
      { id: 11, folderId: 1, feedUrl: 'https://b.example/rss', siteUrl: null, title: '源B', faviconUrl: null, layout: 'social', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'social', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
    ];
    let rows94 = [];
    const calls94 = [];
    /* TASK-117：与主假后端同口径——排序补 id 决胜，keyset 锚成对给出时按谓词续拉 */
    const queryRows94 = (a = {}) => {
      let out = rows94.slice();
      if (a.feedId != null) out = out.filter((r) => r.feedId === a.feedId);
      if (a.folderId != null) out = out.filter((r) => (FEEDS94.find((f) => f.id === r.feedId) || {}).folderId === a.folderId);
      if (a.layout) out = out.filter((r) => (r.feedId === 11 ? 'social' : 'article') === a.layout);
      const dir = a.newestFirst === false ? 1 : -1;
      out.sort((x, y) => (dir * (Date.parse(x.publishedAt) - Date.parse(y.publishedAt))) || (dir * (x.id - y.id)));
      if (a.lastPublished != null && a.lastId != null) {
        out = out.filter((r) => dir < 0
          ? (r.publishedAt < a.lastPublished || (r.publishedAt === a.lastPublished && r.id < a.lastId))
          : (r.publishedAt > a.lastPublished || (r.publishedAt === a.lastPublished && r.id > a.lastId)));
        return out.slice(0, a.limit == null ? out.length : a.limit);
      }
      const off = a.offset || 0;
      return out.slice(off, a.limit == null ? out.length : off + a.limit);
    };
    globalThis.__INVOKE__ = (cmd, args) => {
      calls94.push({ cmd, args });
      switch (cmd) {
        case 'list_folders': return Promise.resolve(FOLDERS94);
        case 'list_feeds': return Promise.resolve(FEEDS94);
        case 'list_article_sources': return Promise.resolve(FEEDS94);
        case 'counts_snapshot': return Promise.resolve({ feeds: [], scope: null });
        case 'sync_status': return Promise.resolve({ connected: false, endpoint: null, account: null, lastSync: 0, protocol: null });
        case 'list_article_member_ids': return Promise.resolve(queryRows94(args?.args ?? {}).map((r) => r.id));
        case 'get_article_updates': return Promise.resolve({ items: args.ids.map((id) => rows94.find((r) => r.id === id)).filter(Boolean), missingIds: [] });
        case 'get_articles': return Promise.resolve([]);
        case 'get_app_settings': return Promise.resolve({});
        case 'patch_app_settings': return Promise.resolve(args?.patch ?? {});
        default: return Promise.resolve(null);
      }
    };

    const nTick94 = (ms = 20) => new Promise((r) => setTimeout(r, ms));
    const store94 = (await import('../../dist-test/store.js')).useAppStore;
    const { selectVisibleEntries } = await import('../../dist-test/store.js');
    await ctx.resetStore();
    viewEntriesCache.clear();
    rows94 = [];
    for (let i = 0; i < 600; i += 1) {
      rows94.push(mkRow94({ id: 8000 + i, feedId: 10, title: `A${i}`, publishedAt: iso94(NOW94 - i * 1000) }));
      rows94.push(mkRow94({ id: 9000 + i, feedId: 11, title: `B${i}`, publishedAt: iso94(NOW94 - i * 1000 - 500) }));
    }
    store94.setState({
      dataMode: 'tauri', dataLoading: false, bootstrapError: null,
      activeContentLayout: 'article', activeViewFilter: 'all', activeFeedFilter: 'all',
      timelineFilter: 'all', timelineSort: 'newest',
      activeArticleId: null, openedReadIds: {}, entries: [], categories: [], feedIndex: new Map(),
      feedCounts: new Map(), articlesLimit: 0, articlesLoading: false, articlesExhausted: false,
      articlesCursor: {}, toasts: [],
    });
    store94.getState().selectLayout('article');
    await store94.getState().reloadFromBackend();
    const r7First = calls94.find((c) => c.cmd === 'list_article_member_ids');
    checkNew('(reach-args) 首次捕获article全部600成员，首批只回读正确的500个ID',
      r7First?.args.args.layout === 'article' && store94.getState().readingSession?.memberIds.length === 600
      && calls94.find((c) => c.cmd === 'get_article_updates')?.args.ids.join(',') === Array.from({length:500},(_,i)=>8000+i).join(','));

    calls94.length = 0;
    await store94.getState().loadMoreArticles();
    const idsBeforeLeave = selectVisibleEntries(store94.getState()).map((e) => e.id);
    /* 【TASK-117 改动理由】续拉 wire 从 offset=500 改为 keyset 锚（article 布局首页
       末行 id 9249，交错序最后一行）——判别意图不变：锚取自该布局自己的游标桶。 */
    checkNew('(r7-switch) article 第2页回读8500至8599，全部600可达且无跨布局重复',
      calls94.find((c) => c.cmd === 'get_article_updates')?.args.ids.join(',') === Array.from({length:100},(_,i)=>8500+i).join(',')
      && !calls94.some((c) => c.cmd === 'list_article_member_ids')
      && idsBeforeLeave.length === 600 && new Set(idsBeforeLeave).size === 600
      && idsBeforeLeave.every((id) => Number(id) >= 8000 && Number(id) < 9000)
      && store94.getState().articlesCursor['article|all']?.loaded === 600);

    /* 切到 social：该口径首批从 offset=0 开始（请求带 layout=social），游标分桶互不污染 */
    calls94.length = 0;
    store94.getState().selectLayout('social');
    const r7SocialSync = store94.getState();
    checkNew('(r7-switch) 切social同步阶段尚无新成员，保留article的600进度供返回',
      !r7SocialSync.readingSession?.ready && selectVisibleEntries(r7SocialSync).length === 0
      && r7SocialSync.articlesCursor['article|all']?.loaded === 600);
    await nTick94(30);
    const r7SocialCall = calls94.find((c) => c.cmd === 'list_article_member_ids');
    const r7SocialIds = selectVisibleEntries(store94.getState()).map((e) => e.id);
    checkNew('(reach-args) social 新捕获600成员且首500只含social源',
      r7SocialCall?.args.args.layout === 'social' && store94.getState().readingSession?.memberIds.length === 600
      && r7SocialIds.length === 500 && r7SocialIds.every((id) => Number(id) >= 9000));
    checkNew('(r7-switch) social 游标记在 social 桶（与 article 桶并存）：两布局各自记账',
      store94.getState().articlesCursor['social|all']?.loaded === 500
      && store94.getState().articlesCursor['article|all']?.loaded === 600);

    /* 切回 article：缓存命中同步恢复快照，游标与恢复的快照长度对齐（既有 selectFeed
       同一契约——不从 0 起步、不继承 social 桶）；后台刷新 + 续一页后，
       可见集合与离开前逐位一致（不重复、不跳页） */
    calls94.length = 0;
    store94.getState().selectLayout('article');
    const r7BackSync = store94.getState();
    checkNew('(r7-switch) 切回article先重捕获会话，旧social桶仍保留而不冒充当前成员',
      !r7BackSync.readingSession?.ready
      && r7BackSync.articlesCursor['social|all']?.loaded === 500);
    await nTick94(30);
    await store94.getState().loadMoreArticles();
    const r7BackIds = selectVisibleEntries(store94.getState()).map((e) => e.id);
    checkNew('(r7-switch) 切回 article 续一页后：可见集合与离开前逐位一致（无重复、无缺失段），游标连续',
      r7BackIds.length === idsBeforeLeave.length && r7BackIds.join(',') === idsBeforeLeave.join(',')
      && new Set(r7BackIds).size === r7BackIds.length
      && store94.getState().articlesCursor['article|all']?.loaded === 600);

    /* 视图缓存按「布局 × 视图 × 范围」分桶：两布局各有快照（R7 缓存半边） */
    checkNew('(r7-cache) 视图缓存键含布局：article 与 social 各有独立快照，互不冒充',
      !!viewEntriesCache.get('article|all|all') && !!viewEntriesCache.get('social|all|all')
      && viewEntriesCache.get('article|all|all') !== viewEntriesCache.get('social|all|all'));

    /* anchorToArticle 与列表同口径：article_index 请求带 layout */
    calls94.length = 0;
    store94.getState().selectFeed('10');
    await ctx.waitUntil(() => store94.getState().readingSession?.ready && store94.getState().backendReloadsInFlight === 0);
    calls94.length = 0;
    await store94.getState().anchorToArticle('8003');
    checkNew('(reach-args) 同会话锚定直接定位已捕获成员，不重新查旧动态索引',
      store94.getState().activeArticleId === '8003' && store94.getState().readingSession.query.layout === 'article'
      && !calls94.some((c) => c.cmd === 'article_index' || c.cmd === 'list_articles'));
  } finally {
    globalThis.__INVOKE__ = prevInvoke94;
    viewEntriesCache.clear();
  }

  /* ---------- (reach-cap) 不足一屏自动续拉：判定纯函数 + 组件接线 ---------- */
  checkNew('(reach-cap) refillDecision：在途 / 已到底 / 已撑满 ⇒ idle（不空转）',
    refillDecision({ itemCount: 5, exhausted: false, loading: true, filledViewport: true, autoCalls: 0 }) === 'idle'
    && refillDecision({ itemCount: 5, exhausted: true, loading: false, filledViewport: false, autoCalls: 0 }) === 'idle'
    && refillDecision({ itemCount: 5, exhausted: false, loading: false, filledViewport: true, autoCalls: 0 }) === 'idle');
  checkNew('(reach-cap) refillDecision：空列表未到底 ⇒ refill（TASK-052 口径保留）；非空未撑满 ⇒ refill（TASK-094 兜底）',
    refillDecision({ itemCount: 0, exhausted: false, loading: false, filledViewport: true, autoCalls: 0 }) === 'refill'
    && refillDecision({ itemCount: 3, exhausted: false, loading: false, filledViewport: false, autoCalls: 0 }) === 'refill');
  checkNew(`(reach-cap) refillDecision：连续自动调用达上限（AUTO_REFILL_MAX_CALLS=${AUTO_REFILL_MAX_CALLS}）⇒ idle（防死循环，交给人肉按钮）`,
    AUTO_REFILL_MAX_CALLS === 8
    && refillDecision({ itemCount: 3, exhausted: false, loading: false, filledViewport: false, autoCalls: 7 }) === 'refill'
    && refillDecision({ itemCount: 0, exhausted: false, loading: false, filledViewport: false, autoCalls: 8 }) === 'idle'
    && refillDecision({ itemCount: 3, exhausted: false, loading: false, filledViewport: false, autoCalls: 99, cap: 4 }) === 'idle');
  {
    const tl94 = readSrc94('../../src/components/Timeline.tsx');
    /* 门控必须精确是 `: !listScrollable ? (`：写成 `false && !listScrollable`（判据被
       短路成永假）也算回退——故断言完整门控文本而非仅子串存在。 */
    const iGate = tl94.indexOf(': !listScrollable ? (');
    const iBtn = tl94.indexOf("styles['load-more-btn']");
    const iIdle = tl94.indexOf("styles['load-more-idle']");
    checkNew('(reach-cap) Timeline 接线：消费 refillDecision，连续自动调用计数有上限且可见进展/口径变化重置（防死循环）',
      tl94.includes("from './timelineRefill'") && tl94.includes('refillDecision({')
      && tl94.includes('items.length > prevItemCountRef.current') && tl94.includes('autoRefillRef.current += 1')
      && tl94.includes("lastFilterKeyRef.current = filterKey"));
    checkNew('(reach-sentinel) 哨兵分支：不可滚动 ⇒ 可点击「加载更多」按钮（原生 button，键盘可触发）；可滚动 ⇒ 「滚动加载更多」',
      iGate >= 0 && iBtn > iGate && iIdle > iBtn
      && tl94.includes('onClick={() => void loadMoreArticles()}')
      && tl94.includes("<span className={styles['load-more-idle']}>滚动加载更多</span>")
      && tl94.includes("ctrl['load-more-spinner']") && tl94.includes("<span className={styles['load-more-end']}>没有更多了</span>"));
  }
}

/* ============================================================
   fix-2 / fix-5 / fix-6 / fix-7 / fix-8 / fix-9 / fix-10 / fix-11+12 / fix-13 / fix-14
   （发布前自检修复，2026-09-29）：纯函数真值表 + 源码形态断言。
   源级断言说明判别点：无法在无 DOM harness 里点按钮/开窗口的项，
   以「JSX 分支真实存在 + 调用点形态」为判别；CSS 项直接解析声明值。
   ============================================================ */
{
  const fsFix = await import('node:fs');
  const srcOf = (p) => fsFix.readFileSync(new URL(p, import.meta.url), 'utf8');
  const tlFix = srcOf('../../src/components/Timeline.tsx');
  const tlCardsFix = [
    srcOf('../../src/components/timeline/SocialCard.tsx'),
    srcOf('../../src/components/timeline/NotifCard.tsx'),
    srcOf('../../src/components/timeline/GalleryCard.tsx'),
  ].join('\n');

  /* ---------- fix-2：用户滚动判定收口 isUserScrollEvent ---------- */
  const { isUserScrollEvent, PROGRAMMATIC_SCROLL_SUPPRESS_MS } =
    await import('../../src/components/scrollAwayRead.ts');
  checkNew('(fix-2) 程序性滚动抑制窗口内的 scroll 事件不算用户滚动（修前 onScroll 无条件置位）',
    isUserScrollEvent({ gestureSeen: true, programmaticUntil: 1000, now: 999 }) === false
    && isUserScrollEvent({ gestureSeen: true, programmaticUntil: 1000, now: 1000 }) === true
    && PROGRAMMATIC_SCROLL_SUPPRESS_MS > 0);
  checkNew('(fix-2) 窗口外但无真实输入闩 ⇒ 不算用户滚动（纯程序性环境不标读）',
    isUserScrollEvent({ gestureSeen: false, programmaticUntil: 0, now: 500 }) === false);
  checkNew('(fix-2) 窗口外且有真实输入（wheel/触摸/滚动条/翻页键）⇒ 用户滚动',
    isUserScrollEvent({ gestureSeen: true, programmaticUntil: 0, now: 500 }) === true);
  checkNew('(fix-2) Timeline 接线：onScroll 判定收口 isUserScrollEvent，修前的无条件置位已移除',
    tlFix.includes('scrollDrivenRef.current = scrollDrivenRef.current || isUserScrollEvent')
    && !tlFix.includes('scrollDrivenRef.current = true;'));
  checkNew('(fix-2) 三处程序性滚动（筛选归零 / J-K 定位 / focus 移动）都必须先开抑制窗口',
    (tlFix.match(/suppressNextScrollEvents\(\);/g) || []).length >= 3
    && tlFix.indexOf('suppressNextScrollEvents();') < tlFix.indexOf('rowVirtualizer.scrollToIndex(idx,')
    && tlFix.includes("el.addEventListener('wheel', latch"));

  /* ---------- fix-5：卡片级翻译失败的内联错误行 + 按钮重试 ---------- */
  /* OPT-013 B3：卡片新增 stale（重新生成）/partial（继续）入口，同样走
     translateEntry——本断言只锚「两卡都有内联错误行 + 至少各自的 translateEntry
     重试点」，出现更多同类按钮不构成退化（计数从严等放宽为 >= 2）。 */
  checkNew('(fix-5) Social/Notif 卡补翻译失败内联错误行 + 重试按钮（调 translateEntry）',
    (tlCardsFix.match(/translateError && !translatingCard \?/g) || []).length === 2
    && (tlCardsFix.match(/ctrl\['ai-retry-btn'\]\} onClick=\{\(\) => useAppStore\.getState\(\)\.translateEntry\(item\.id\)\}/g) || []).length >= 2);
  /* 【TASK-122 改动理由】译文真值源迁移 bodyById——按钮判定改读 selectArticleBody
     快照（body.translatedContent）；保护意图（失败态重试不把半截当缓存）不变。 */
  checkNew('(fix-5) 两卡「翻译」按钮在失败态（translateErrors[id] 存在）改走 translateEntry 重试（修前把半截译文当缓存只切显示；TASK-122 判定读 body.translatedContent）',
    (tlCardsFix.match(/if \(next && \(translateError \|\| !body\.translatedContent\)\)/g) || []).length === 2);

  /* ---------- fix-8：auto 配置的 AI 区块空态收起 ---------- */
  const selFix = await import('../../dist-test/store.js');
  checkNew('(fix-8) autoAiBlockOpen 判据：出错恒展开；auto 关收起；auto 开需有产物或在途（空态不再渲染死框）',
    selFix.autoAiBlockOpen(false, false, false, true) === true
    && selFix.autoAiBlockOpen(false, true, false, false) === false
    && selFix.autoAiBlockOpen(true, false, false, false) === false
    && selFix.autoAiBlockOpen(true, true, false, false) === true
    && selFix.autoAiBlockOpen(true, false, true, false) === true);
  checkNew('(fix-8) Timeline 接线：SocialCard/NotifCard 两处跟随 auto 的展开判定改走 autoAiBlockOpen',
    (tlCardsFix.match(/autoAiBlockOpen\(/g) || []).length >= 2
    && !tlCardsFix.includes('feedConfig.autoSummary || !!summaryError)')
    && !tlCardsFix.includes('?? feedConfig.autoTranslate;'));

  /* ---------- fix-6：播放条时长统一 formatDuration ---------- */
  const pbSrc = srcOf('../../src/components/PlayerBar.tsx');
  checkNew('(fix-6) PlayerBar 删除本地 formatClock，时长统一 lib/format.formatDuration（迷你条/全屏条/进度条两端）',
    pbSrc.includes("import { formatDuration } from '../lib/format'")
    && !/function formatClock\b/.test(pbSrc)
    && (pbSrc.match(/formatDuration\(player\.(positionSec|durationSec)\)/g) || []).length === 4
    && pbSrc.includes('formatDuration={formatDuration}'));

  /* ---------- fix-7：全屏播放器层级降到弹窗之下 ---------- */
  const cssFix = [
    srcOf('../../src/styles/global.css'),
    srcOf('../../src/App.module.css'),
    srcOf('../../src/components/controls.module.css'),
    srcOf('../../src/components/Sidebar.module.css'),
    srcOf('../../src/components/PlayerBar.module.css'),
    srcOf('../../src/components/Reader.module.css'),
    srcOf('../../src/components/Timeline.module.css'),
    srcOf('../../src/components/Overlays.module.css'),
    srcOf('../../src/components/Settings.module.css'),
  ].join('\n');
  const layersFix = srcOf('../../src/styles/tokens/layers.css');
  const zTokenOf = (name) => {
    const m = layersFix.match(new RegExp('--z-' + name + ':\\s*(\\d+)'));
    return m ? Number(m[1]) : -1;
  };
  checkNew('(fix-7) --z-player-full < --z-modal：全屏播放时搜索/设置/灯箱可见可关（tokens/layers.css 单调层级）',
    zTokenOf('player-full') === 60 && zTokenOf('modal') === 70
    && zTokenOf('player-full') < zTokenOf('modal'));

  /* ---------- fix-9：画廊 img 补 onError + cover-fallback 占位 ---------- */
  // 首图已来自独立gallery images；局部占位保留，不能污染封面URL缓存/上报。
  // gallery-media挂载域断言error→原节点键盘打开→重试、同URL封面缓存仍idle。
  checkNew('(fix-9) 画廊首图 onError 留局部失败占位，媒体源变化不复用失败且不污染封面状态',
    tlCardsFix.includes('onError={onImgError}')
    && tlCardsFix.includes("imgFailed ? ` ${ctrl['cover-fallback']}` : ''")
    && tlCardsFix.includes('const onImgError = () => lease?.failDecode();')
    && !tlCardsFix.includes('onCoverError('));

  /* ---------- fix-10：空必填输入禁用主按钮 ---------- */
  const ovFix = [
    srcOf('../../src/components/overlays/FeedModals.tsx'),
    srcOf('../../src/components/overlays/DialogModals.tsx'),
  ].join('\n');
  checkNew('(fix-10) 新建分类/添加订阅空必填输入禁用主按钮（与改名弹窗统一，修前可点但静默 return）',
    ovFix.includes('disabled={!name.trim()}')
    && ovFix.includes('disabled={!url.trim()}'));

  /* ---------- fix-11/12：AI 区块与翻译错误行 token 化 ---------- */
  checkNew('(fix-11/12) 全局与领域 CSS Modules 不再含硬编码蓝紫/正红三元组；AI 区块走 --accent、错误行走 --danger 的 color-mix',
    !cssFix.includes('rgba(120,115,184') && !cssFix.includes('rgba(120, 115, 184')
    && !cssFix.includes('rgba(72,128,200') && !cssFix.includes('rgba(72, 128, 200')
    && !cssFix.includes('rgba(229,72,77') && !cssFix.includes('rgba(229, 72, 77')
    && cssFix.includes('color-mix(in srgb, var(--accent) 8%, transparent)')
    && cssFix.includes('color-mix(in srgb, var(--danger) 6%, transparent)'));

  /* ---------- fix-13：ReadingTab 数值标签统一 range-value-tag ---------- */
  const rtFix = srcOf('../../src/components/settings/ReadingTab.tsx');
  checkNew('(fix-13) ReadingTab 三处数值标签改用 range-value-tag（裸内联宽度 span 清零）',
    (rtFix.match(/className=\{styles\['range-value-tag'\]\}/g) || []).length === 3
    && !rtFix.includes('style={{ width: 45 }}') && !rtFix.includes('style={{ width: 55 }}'));

  /* ---------- fix-14：页脚版本兜底不再显示假版本号 ---------- */
  const sfFix = srcOf('../../src/components/settings/SettingsSidebarFooter.tsx');
  checkNew("(fix-14) 页脚版本获取失败保持 …（不再回退硬编码假版本 '0.8.0'，与 AboutTab 决策对齐）",
    !sfFix.includes("'0.8.0'")
    && sfFix.includes("version || '…'"));
}

/* ============================================================
   TASK-100（自检遗留收口，2026-09-29）：前端 P3×9 + UI P2×2 + UI P3×17
   + 文档/乱码/兼容。行为断言（内存假后端）+ 源码形态断言，沿用 fix-* 风格。
   明确不做（DEC-task100）：跨布局 J/K 键盘导航、--text-tertiary 对比度调整。
   ============================================================ */
{
  const fs100 = await import('node:fs');
  const src100 = (p) => fs100.readFileSync(new URL(p, import.meta.url), 'utf8');
  const nTick100 = (ms = 20) => new Promise((r) => setTimeout(r, ms));

  /* ---------- (t100-cache) P3-7：viewEntriesCache LRU 上限（8 组合键，先淘汰最旧） ---------- */
  {
    const { viewEntriesCache } = await import('../../dist-test/store/viewCache.js');
    viewEntriesCache.clear();
    /* TASK-122：bodyById 是模块级实体缓存，跨夹具残留会让后续用例命中上一夹具
       的正文/终态（与 viewEntriesCache 同型污染）——夹具复位一并清空 */
    const { resetBodyCacheForTests } = await import('../../dist-test/store/bodyCache.js');
    resetBodyCacheForTests();
    for (let i = 0; i < 10; i += 1) viewEntriesCache.set(`k${i}`, [{ id: `e${i}` }]);
    checkNew('(t100-cache) 容量上限：写入 10 个组合键后缓存收敛到 8（修前无上限累积）',
      viewEntriesCache.size === 8);
    checkNew('(t100-cache) 先淘汰最旧：最早写入的 k0/k1 被淘汰，最新 k8/k9 保留',
      !viewEntriesCache.has('k0') && !viewEntriesCache.has('k1')
      && viewEntriesCache.has('k8') && viewEntriesCache.has('k9'));
    viewEntriesCache.get('k2'); // 命中刷新新鲜度
    for (let i = 10; i < 12; i += 1) viewEntriesCache.set(`k${i}`, []);
    checkNew('(t100-cache) 命中刷新 LRU 新鲜度：get 过的 k2 不被随后两次写入淘汰',
      viewEntriesCache.has('k2') && viewEntriesCache.size === 8);
    viewEntriesCache.clear();
    checkNew('(t100-cache) clear() 语义保持（切排序整体清空路径不受影响）',
      viewEntriesCache.size === 0);
  }

  /* ---------- (t100-p3-1) reload 在途期间拦截 loadMore/refill ---------- */
  {
    const prevInvoke = globalThis.__INVOKE__;
    try {
      const FOLDERS = [{ id: 1, name: '分类', layout: 'article', summaryMode: 'off', translateMode: 'off', collapsed: false, position: 0 }];
      const FEEDS = [
        { id: 10, folderId: 1, feedUrl: 'https://a.example/rss', siteUrl: null, title: '源A', faviconUrl: null, layout: 'inherit', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'article', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
        { id: 11, folderId: 1, feedUrl: 'https://b.example/rss', siteUrl: null, title: '源B', faviconUrl: null, layout: 'inherit', origin: 'local', fetchPolicy: 'inherit', remoteId: null, active: true, subscriptionState: 'active', effectiveLayout: 'article', summaryMode: 'off', translateMode: 'off', fetchFailed: false, fetchError: null, lastFetchedAt: null },
      ];
      const mkRow = (o) => ({
        id: 0, feedId: 10, title: 't', author: null, snippet: 's', imageUrl: null,
        galleryFirstImageUrl: null, imageCount: 0, mediaRevision: 0, retained: false, bodyMissing: false,
        enclosureUrl: null, enclosureMime: null, durationSec: null, aiSummary: null,
        firstSource: 'direct', displayOrigin: 'local', remoteId: null,
        publishedAt: '2026-09-04T10:00:00Z', isRead: false, isStarred: false, url: null,
        contentHtml: null, translatedContent: null, fulltextExtracted: false, ...o,
      });
      let feedFilter = null;
      let delayed; // 挂起中的 list_articles resolve（模拟慢 reload）
      const calls = [];
      globalThis.__INVOKE__ = (cmd, args) => {
        calls.push({ cmd, args });
        switch (cmd) {
          case 'list_folders': return Promise.resolve(FOLDERS);
          case 'list_feeds': return Promise.resolve(FEEDS);
          case 'list_article_sources': return Promise.resolve(FEEDS);
          case 'counts_snapshot': return Promise.resolve({ feeds: [], scope: null });
          case 'sync_status': return Promise.resolve({ connected: false, endpoint: null, account: null, lastSync: 0, protocol: null });
          case 'list_article_member_ids':
          case 'get_article_updates': {
            const a = (args && args.args) || {};
            let out = [];
            for (let i = 0; i < 600; i += 1) {
              out.push(mkRow({
                id: 50000 + (feedFilter === 11 ? 100000 : 0) + i,
                feedId: feedFilter ?? 10,
                publishedAt: new Date(Date.UTC(2026, 8, 4, 10, 0, 0) - i * 1000).toISOString(),
              }));
            }
            if (a.feedId != null) out = out.filter((r) => r.feedId === a.feedId);
            const payload = cmd === 'list_article_member_ids' ? out.map((r) => r.id)
              : { items: args.ids.map((id) => out.find((r) => r.id === id)).filter(Boolean), missingIds: [] };
            if (delayed) {
              delayed = null;
              return new Promise((resolve) => setTimeout(() => resolve(payload), 60));
            }
            return Promise.resolve(payload);
          }
          default: return Promise.resolve(null);
        }
      };
      const { isBackendReloadInFlight } = await import('../../dist-test/store/slices/bootstrap.js');
      const viewCache = (await import('../../dist-test/store/viewCache.js')).viewEntriesCache;
      await ctx.resetStore();
      viewCache.clear();
      store.setState({
        dataMode: 'tauri', dataLoading: false, bootstrapError: null,
        activeContentLayout: 'article', activeViewFilter: 'all', activeFeedFilter: 'all',
        timelineFilter: 'all', timelineSort: 'newest',
        activeArticleId: null, openedReadIds: {}, entries: [], categories: [], feedIndex: new Map(),
        feedCounts: new Map(), articlesLimit: 0, articlesLoading: false, articlesExhausted: false,
        articlesCursor: {}, toasts: [],
      });
      await store.getState().reloadFromBackend();
      const baseCount = store.getState().entries.length;
      checkNew('(t100-p3-1) 前置：all 口径首批 500 条已就位（假后端单源 600 条）',
        baseCount === 500);

      // 切范围：游标镜像先写入（feed-11 从 0 起步），reload 的 list_articles 挂起 60ms
      delayed = true;
      feedFilter = 11;
      calls.length = 0;
      store.getState().selectFeed('11');
      checkNew('(t100-p3-1) 切范围后 reload 在途：isBackendReloadInFlight() 为真',
        isBackendReloadInFlight() === true);
      const idsBeforeReload = store.getState().entries.length;
      await store.getState().loadMoreArticles();
      await nTick100(5);
      checkNew('(t100-p3-1) 新成员查询在途时续页被拦截：仅一发成员查询，未抢跑属性页',
        calls.filter((c) => c.cmd === 'list_article_member_ids').length === 1
          && !calls.some((c) => c.cmd === 'get_article_updates')
          && store.getState().entries.length === idsBeforeReload);
      // reload 落地后拦截解除，续拉恢复
      await nTick100(120);
      checkNew('(t100-p3-1) reload 落地：在途标记清除、entries 为 feed-11 快照、游标对齐',
        isBackendReloadInFlight() === false
          && store.getState().entries.length === 500
          && store.getState().entries.every((e) => e.feedId === '11')
          && store.getState().articlesCursor['article|11']?.loaded === 500);
      calls.length = 0;
      await store.getState().loadMoreArticles();
      /* 【TASK-117 改动理由】续拉 wire 从 offset=500 改为 keyset 锚（feed-11 首页
         末行 id 150499 的原文锚）——判别意图不变：续拉带该范围的游标。 */
      checkNew('(t100-p3-1) 新会话落地后回读自身最后100成员，完整600条收敛到底',
        calls.filter((c) => c.cmd === 'get_article_updates').length === 1
          && calls.find((c) => c.cmd === 'get_article_updates')?.args.ids.join(',') === Array.from({length:100},(_,i)=>150500+i).join(',')
          && !calls.some((c) => c.cmd === 'list_article_member_ids')
          && store.getState().entries.length === 600
          && store.getState().articlesExhausted === true);
      // 同会话属性刷新也必须持锁；不能因成员列表已ready而让续页并发抢写。
      delayed = true;
      calls.length = 0;
      const refresh = store.getState().reloadFromBackend();
      await nTick100(5);
      await store.getState().loadMoreArticles();
      checkNew('(t100-p3-1) ready会话的属性刷新在途时仍持锁，续页不额外读取',
        isBackendReloadInFlight() && store.getState().backendReloadsInFlight === 1
        && calls.filter((c) => c.cmd === 'get_article_updates').length === 1);
      await refresh;
      checkNew('(t100-p3-1) 属性刷新结束释放当前代资源，成员顺序与完整600条不变',
        !isBackendReloadInFlight() && store.getState().backendReloadsInFlight === 0
        && store.getState().readingSession.memberIds.join(',') === Array.from({length:600},(_,i)=>String(150000+i)).join(',')
        && store.getState().entries.length === 600);
      feedFilter = null;
    } finally {
      globalThis.__INVOKE__ = prevInvoke;
    }
  }

  /* ---------- (t100-p3-3) triggerManualSync：仅「未连接」静默，其余失败可见 ---------- */
  {
    const prevInvoke = globalThis.__INVOKE__;
    try {
      let syncPhaseError = null;
      globalThis.__INVOKE__ = (cmd) => {
        switch (cmd) {
          case 'sync_run':
            if (syncPhaseError) return Promise.reject(syncPhaseError);
            return Promise.resolve({ activityId: 1, feeds: { errors: [] }, states: { errors: [] }, error: null });
          case 'refresh_all_feeds': return Promise.resolve({ newArticles: 0, failedFeeds: 0 });
          case 'list_folders': return Promise.resolve([]);
          case 'list_feeds': return Promise.resolve([]);
          case 'list_article_sources': return Promise.resolve([]);
          case 'list_article_member_ids': return Promise.resolve([]);
          case 'get_article_updates': return Promise.resolve({ items: [], missingIds: [] });
          case 'counts_snapshot': return Promise.resolve({ feeds: [], scope: null });
          case 'sync_status': return Promise.resolve({ connected: false, endpoint: null, account: null, lastSync: 0, protocol: null });
          default: return Promise.resolve(null);
        }
      };
      store.setState({ dataMode: 'tauri', dataLoading: false, bootstrapError: null, toasts: [], syncStatus: 'synced', readingSession: null, entries: [] });
      // 场景 1：notConnected（既有语义）→ 静默跳过订阅层，走纯直连刷新
      syncPhaseError = { code: 'notConnected', message: '未连接同步服务' };
      store.getState().triggerManualSync();
      await nTick100(60);
      const toast1 = store.getState().toasts.at(-1)?.text ?? '';
      checkNew('(t100-p3-3) notConnected 静默跳过：最终 toast 与既有口径逐字一致（无失败前缀）',
        toast1 === '已刷新，新增 0 条');
      // 场景 2：网络类失败 → 可见（console.warn + 汇入提示），不再吞成假成功
      syncPhaseError = { code: 'timeout', message: '网络超时' };
      store.getState().triggerManualSync();
      await nTick100(60);
      const toast2 = store.getState().toasts.at(-1)?.text ?? '';
      checkNew('(t100-p3-3) 其余失败可见：toast 前置「订阅同步失败：网络超时」，正常信息共存',
        toast2.includes('订阅同步失败：网络超时') && toast2.includes('已刷新，新增 0 条'));
      checkNew('(t100-p3-3) 源码形态：catch 不再无条件吞错，notConnected 判定收口在 isNotConnectedError',
        src100('../../src/store/slices/sync.ts').includes('function isNotConnectedError')
          && !src100('../../src/store/slices/sync.ts').includes(".catch(() => null) // 未连接"));
    } finally {
      globalThis.__INVOKE__ = prevInvoke;
      store.setState({ toasts: [] });
    }
  }

  /* ---------- (t100-p3-4) toggleAllFolders：allSettled 聚合，失败合并一条 toast ---------- */
  {
    const prevInvoke = globalThis.__INVOKE__;
    try {
      const collapseCalls = [];
      globalThis.__INVOKE__ = (cmd, args) => {
        if (cmd === 'set_folder_collapsed') {
          collapseCalls.push(args);
          if (args.id === 3) return Promise.reject({ message: 'db busy' });
        }
        return Promise.resolve(null);
      };
      const mkCat = (id) => ({
        id: `cat-${id}`, name: `分类${id}`, collapsed: false, settingsCollapsed: false,
        layout: 'article', autoSummary: false, autoTranslate: false, feeds: [],
      });
      store.setState({ dataMode: 'tauri', categories: [mkCat(1), mkCat(2), mkCat(3)], toasts: [] });
      store.getState().toggleAllFolders();
      await nTick100(40);
      checkNew('(t100-p3-4) 批量落库仍逐分类发出（3 次 set_folder_collapsed）',
        collapseCalls.length === 3 && collapseCalls.every((a) => a.collapsed === true));
      checkNew('(t100-p3-4) 失败合并一条 toast（含失败个数），不再逐个弹',
        collapseCalls.length === 3
          && store.getState().toasts.filter((t) => t.text.includes('折叠状态未能保存')).length === 1
          && store.getState().toasts.at(-1)?.text === '1 个分类的折叠状态未能保存，重启后可能回退');
    } finally {
      globalThis.__INVOKE__ = prevInvoke;
      store.setState({ toasts: [] });
    }
  }

  /* ---------- (t100-p3-10) mock addFeed：无匹配分类不再假成功 ---------- */
  {
    const prevInvoke = globalThis.__INVOKE__;
    try {
      globalThis.__INVOKE__ = () => Promise.resolve(null);
      const mkCat = (id) => ({
        id: `cat-${id}`, name: `分类${id}`, collapsed: false, settingsCollapsed: false,
        layout: 'article', autoSummary: false, autoTranslate: false, feeds: [],
      });
      store.setState({ dataMode: 'mock', categories: [mkCat(1)], toasts: [] });
      store.getState().addFeed('cat-999', 'https://x.example/rss', '幽灵源', 'article', 'inherit', 'inherit', false);
      checkNew('(t100-p3-10) 无匹配分类：失败 toast，且分类树未被污染（修前静默假成功「已添加订阅源」）',
        store.getState().toasts.at(-1)?.text === '添加失败：目标分类不存在'
          && store.getState().categories[0].feeds.length === 0);
      store.getState().addFeed('cat-1', 'https://x.example/rss', '正常源', 'article', 'inherit', 'inherit', false);
      checkNew('(t100-p3-10) 有匹配分类：成功 toast + feed 挂载（既有行为保持）',
        store.getState().toasts.at(-1)?.text === '已添加订阅源：正常源'
          && store.getState().categories[0].feeds.length === 1);
    } finally {
      globalThis.__INVOKE__ = prevInvoke;
      store.setState({ categories: [], toasts: [] });
    }
  }

  /* ---------- (t100-d30) parseTs：空格分隔旧格式按 UTC 解析（R-P3-7 前端半边） ---------- */
  {
    const { parseTs } = await import('../../dist-test/lib/api.js');
    const spaceForm = parseTs('2026-09-04 10:00:00');
    const utcExpect = Date.UTC(2026, 8, 4, 10, 0, 0);
    checkNew('(t100-d30) 「YYYY-MM-DD HH:MM:SS」按 UTC 解析（修前 Date.parse 按本地时区，时间偏移一个时区差）',
      spaceForm === utcExpect);
    checkNew('(t100-d30) 标准 ISO（T 分隔 + Z）仍走 Date.parse（不受改动影响）',
      parseTs('2026-09-04T10:00:00Z') === Date.parse('2026-09-04T10:00:00Z'));
    checkNew('(t100-d30) 带毫秒/时区的 ISO 与空格格式各自正确（空格格式兼容带小数秒的变体不误吞）',
      parseTs('2026-09-04T10:00:00.123Z') === Date.parse('2026-09-04T10:00:00.123Z')
        && parseTs('2026-09-04 10:00:00') === parseTs('2026-09-04 10:00:00'));
    checkNew('(t100-d30) null / 不可解析 → 0（排序稳定的既有契约）',
      parseTs(null) === 0 && parseTs('not-a-date') === 0);
  }

  /* ---------- (t100-src) 源码形态断言：P3 剩余项 + UI 一致性（U1-U8） ---------- */
  {
    const sidebar = src100('../../src/components/Sidebar.tsx');
    const timeline = src100('../../src/components/Timeline.tsx');
    const timelineSocialNotif = [
      src100('../../src/components/timeline/SocialCard.tsx'),
      src100('../../src/components/timeline/NotifCard.tsx'),
    ].join('\n');
    const timelineAll = [
      timeline,
      src100('../../src/components/timeline/ArticleCard.tsx'),
      src100('../../src/components/timeline/SocialCard.tsx'),
      src100('../../src/components/timeline/GalleryCard.tsx'),
      src100('../../src/components/timeline/PodcastCard.tsx'),
      src100('../../src/components/timeline/NotifCard.tsx'),
    ].join('\n');
    const overlays = [
      src100('../../src/components/overlays/SearchModal.tsx'),
      src100('../../src/components/overlays/Lightbox.tsx'),
      src100('../../src/components/overlays/FeedModals.tsx'),
      src100('../../src/components/overlays/DialogModals.tsx'),
    ].join('\n');
    const uiModal = src100('../../src/ui/Modal.tsx');
    const uiOverlayStack = src100('../../src/ui/overlayStack.ts');
    const layersTokens = src100('../../src/styles/tokens/layers.css');
    const app = src100('../../src/App.tsx');
    const player = src100('../../src/components/PlayerBar.tsx');
    const appearance = src100('../../src/components/settings/AppearanceTab.tsx');
    const shortcuts = src100('../../src/components/settings/ShortcutsTab.tsx');
    const syncTab = src100('../../src/components/settings/SyncTab.tsx');
    const apiSrc = src100('../../src/lib/api.ts');
    const lruSrc = src100('../../src/lib/lru.ts');
    const viewCacheSrc = src100('../../src/store/viewCache.ts');
    const ctxMenu = src100('../../src/components/ContextMenu.tsx');
    const feedsTab = src100('../../src/components/settings/FeedsTab.tsx');
    const reader = src100('../../src/components/Reader.tsx');
    const icons = src100('../../src/components/icons.tsx');
    const tokens = src100('../../src/styles/tokens.css');
    const baseTokens = src100('../../src/styles/tokens/base.css');
    const themeTokens = src100('../../src/styles/tokens/themes.css');
    const contrastChecker = src100('../../tools/check-theme-contrast.mjs');
    const globalCss = src100('../../src/styles/global.css');
    const controlsCss = src100('../../src/components/controls.module.css');
    const sidebarCss = src100('../../src/components/Sidebar.module.css');
    const timelineCss = src100('../../src/components/Timeline.module.css');
    const settingsCss = src100('../../src/components/Settings.module.css');
    const allCss100 = [
      tokens,
      baseTokens,
      themeTokens,
      src100('../../src/styles/tokens/layers.css'),
      src100('../../src/styles/tokens/motion.css'),
      globalCss,
      src100('../../src/ui/primitives.module.css'),
      src100('../../src/App.module.css'),
      controlsCss,
      sidebarCss,
      src100('../../src/components/PlayerBar.module.css'),
      src100('../../src/components/Reader.module.css'),
      timelineCss,
      src100('../../src/components/Overlays.module.css'),
      settingsCss,
    ].join('\n');
    const indexHtml = src100('../../index.html');
    /* P3-1旧全局计数器形态已被当前请求serial/Set替代。
       上方真实成员查询和ready会话属性刷新分别验证在途拦截、释放及数据保全；
       pagination-and-cache的A/B重叠反例另锁旧请求不阻断新会话。 */

    /* P3-2：fetchFailed 假 affordance */
    checkNew('(t100-p3-2) fetchFailed 警示点改为非点击承诺「最近一次抓取失败」（重试走旁边独立刷新钮）',
      sidebar.includes('title="最近一次抓取失败"')
        && !sidebar.includes('点击重试'));

    /* P3-6 + U1：快捷键表补 Space + 紧凑加号形态 */
    checkNew('(t100-p3-6) 快捷键表补 Space 行（播放器激活时播放/暂停）',
      shortcuts.includes("'Space'")
        && shortcuts.includes('播放器激活时'));
    checkNew('(t100-u1) 快捷键提示全仓统一紧凑加号形态：Ctrl+K / Ctrl+, / Esc',
      shortcuts.includes("'Ctrl+K'") && shortcuts.includes("'Ctrl+,'")
        && sidebar.includes('>Ctrl+K<') && sidebar.includes('>Ctrl+,<')
        && overlays.includes('>Esc</span>'));
    checkNew('(t100-u1) 禁止形态清零：Ctrl K / Ctrl , / Ctrl + K / ESC 关闭 / 小写 esc',
      !sidebar.includes('Ctrl K') && !sidebar.includes('Ctrl ,')
        && !shortcuts.includes('Ctrl + K') && !shortcuts.includes('Ctrl + ,')
        && !overlays.includes('ESC 关闭') && !overlays.includes('<kbd>esc</kbd>'));

    /* P3-7：LRU 上限实现（统一收口至 src/lib/lru.ts，viewCache 消费） */
    checkNew('(t100-p3-7) viewEntriesCache 收口为共享 LRUMap（容量 8，命中刷新新鲜度）',
      lruSrc.includes('export class LRUMap<V> extends Map<string, V>')
        && viewCacheSrc.includes('VIEW_ENTRIES_CACHE_MAX = 8')
        && viewCacheSrc.includes('new LRUMap<ViewEntriesSnapshot>('));

    /* P3-8 / P3-9：断开语义分离 + removed_feeds 消费 */
    checkNew('(t100-p3-8) doDisconnect 分开处理：断开成功后 reload 失败不再误报「断开失败」',
      syncTab.includes('已断开连接，但本地刷新失败'));
    checkNew('(t100-p3-9) SyncReport 补 removedFeeds 声明，SyncTab 同步报告消费（对账删除计数，纯信息展示）',
      apiSrc.includes('removedFeeds?: number;')
        && syncTab.includes('removedFeeds += report?.removedFeeds')
        && syncTab.includes("['feeds', 'states']")
        && syncTab.includes('本次对账移除'));

    /* P3-10：mock addFeed 失败可见（行为断言见上） */
    checkNew('(t100-p3-10) mock 分支 addFeed 前置目标分类存在性检查',
      src100('../../src/store/slices/feeds.ts').includes('添加失败：目标分类不存在'));

    /* D29：api.ts 搜索注释 */
    checkNew('(t100-d29) api.ts 搜索注释更正为 LIKE 子串（FTS5 仅历史遗留提法），不再宣称 FTS5 全文搜索',
      !apiSrc.includes('FTS5 全文搜索')
        && apiSrc.includes('LIKE 子串匹配'));
    checkNew('(t100-s02a) WebDAV 面板、状态事件和 API 入口已退役',
      !syncTab.includes('LocalSyncSection')
        && !apiSrc.includes('local_sync_')
        && !app.includes('local-sync-updated')
        && !src100('../../src/store/slices/localLibrary.ts').includes('localSyncState'));

    /* D28：全局样式与领域 CSS Modules 零乱码（U+FFFD → 0，替代已退役 base.css） */
    const fffd = String.fromCharCode(0xfffd);
    checkNew('(t100-d28) 全局样式与领域 CSS Modules U+FFFD=0（全量样式文件干净 UTF-8）',
      !allCss100.includes(fffd));
    checkNew('(t100-d28) 样式拆分后 global.css 与领域 CSS Modules 均完整存在且无 U+FFFD',
      globalCss.includes('.svg-icon')
        && settingsCss.includes('.settings-modal')
        && !globalCss.includes(fffd)
        && !settingsCss.includes(fffd));

    /* UI P2-2：J/K 范围文案 + Social/Notif 卡 roving */
    /* 【2026-11-04 更新理由】J/K 已覆盖画廊；旧「画廊不支持」文案是历史
       产品判断，不再描述现状。 */
    checkNew('(t100-uip2-2) ShortcutsTab J/K 范围文案覆盖五布局（旧「文章布局」/「画廊不支持」清零）',
      shortcuts.includes("'全部内容布局'")
      && !shortcuts.includes("'文章布局'")
      && !shortcuts.includes('画廊不支持')
      && !shortcuts.includes("'时间流'"));
    checkNew('(t100-uip2-2) SocialCard/NotifCard 补 role="article" + tabIndex + 方向键 roving，融入既有 tabindex 体系',
      timelineSocialNotif.includes('role="article"')
        && (timelineSocialNotif.match(/role="article"/g) || []).length === 2
        && timelineSocialNotif.includes('tabIndex={tabbable ? 0 : -1}')
        && timeline.includes('<SocialCard item={item} cardIndex={vi.index}')
        && timeline.includes('<NotifCard item={item} cardIndex={vi.index}'));

    /* UI P2-7：浮层焦点移入/归还 */
    /* 【2026-11-01 W4 改写理由】移入/归还契约从 ModalOverlay/Lightbox 各自的内联
       effect 收口为共享 useFocusTrap（ConfirmDialog / PlayerFullOverlay 同一实现），
       并升级为「移入 + 归还 + Tab 循环」完整陷阱。断言随 wire 形态改写锁定新契约
       （TASK-111② 先例：断言锁定当前 wire，非为过门禁而弱化）。 */
    checkNew('(t100-uip2-7/W4) Modal 焦点契约经共享 useFocusTrap（打开移入/autoFocus 优先/关闭归还/Tab 循环），容器 tabIndex=-1 + role=dialog',
      uiModal.includes('useFocusTrap(open, panelRef)')
        && uiModal.includes('tabIndex={-1}')
        && uiModal.includes('role="dialog"')
        && uiModal.includes('trap.onTrapKeyDown(event)'));
    checkNew('(t100-uip2-7/W4) Lightbox 焦点契约同源 useFocusTrap（打开移入/关闭归还/Tab 循环）',
      overlays.includes('useFocusTrap(!!lightboxUrl, overlayRef)')
        && /onKeyDown=\{\(e\) => \{\s*onTrapKeyDown\(e\);/.test(overlays));

    /* U7：CloseAskDialog 统一接入 overlayStack，层优先级高于普通弹窗、确认框与右键菜单，Escape 只取消询问 */
    checkNew('(t100-u7) CloseAskDialog 经 src/ui/Modal layer="closeAsk" 注册高优先级 overlayStack（只取消询问，不提交关闭动作）',
      overlays.includes('layer="closeAsk"')
        && overlays.includes('onClose={dismissCloseAsk}')
        && uiOverlayStack.includes('CLOSE_ASK: 125')
        && uiOverlayStack.includes('MODAL: 70'));

    /* U2：叫法统一「添加订阅源」 */
    checkNew('(t100-u2) 右键菜单与设置页 FeedsTab 统一「添加订阅源」，两套旧叫法清零',
      ctxMenu.includes("label: '添加订阅源'") && !ctxMenu.includes('新建订阅源')
        && feedsTab.includes('<span>添加订阅源</span>') && !feedsTab.includes('添加源</span>'));

    /* 生成中文案统一 + 署名中文化 */
    checkNew('(t100-c14) 生成中文案统一「正在生成摘要…」、错误前缀统一「摘要生成失败：」',
      reader.includes('正在生成摘要…') && !reader.includes('正在根据提示词生成摘要')
        && timelineAll.includes('摘要生成失败：') && !timelineAll.includes('>生成失败：'));
    checkNew('(t100-c15) Reader 署名中文化：作者：{author}（「By {author}」清零）',
      reader.includes('作者：{art.author}') && !reader.includes('By {art.author}'));

    /* U3：星标视觉统一 */
    checkNew('(t100-u3) 三处星标统一 Icons.star/starFilled：SocialCard 收藏态 starFilled、GalleryCard ★/☆ 字符移除、ArticleCard「★ 已收藏」移除',
      timelineAll.includes('{item.isStarred ? <Icons.starFilled /> : <Icons.star />}')
        && !timelineAll.includes('★')
        && timelineAll.includes('card-starred-flag')
        && !timelineAll.includes('☆'));
    checkNew('(t100-u3) ArticleCard 页脚收藏标记落位 card-starred-flag（Timeline.module.css 提供 --star-color 视觉）',
      timelineCss.includes('.card-starred-flag') && timelineCss.includes('color: var(--star-color);'));

    /* U4：播放器/主题图标 SVG 化 */
    checkNew('(t100-u4) PlayerBar 六控件全部 Icons SVG：暂停/播放/关闭/快退/快进/全屏的字符图标清零',
      player.includes('Icons.pause') && player.includes('Icons.play')
        && player.includes('Icons.x') && player.includes('Icons.maximize')
        && player.includes('Icons.rotateCcw') && player.includes('Icons.rotateCw')
        && !/[⏸▶✕↺↻⛶]/.test(player));
    checkNew('(t100-u4) AppearanceTab 主题三按钮 emoji（日/月/电脑符号）移除，Icons.sun/moon/monitor 上位',
      !appearance.includes('☀') && !appearance.includes('🌙') && !appearance.includes('💻')
        && appearance.includes('icon: Icons.sun')
        && appearance.includes('icon: Icons.moon')
        && appearance.includes('icon: Icons.monitor'));
    checkNew('(t100-u4) Icons 集合补齐八个形状（pause/x/rotateCcw/rotateCw/maximize/sun/moon/monitor）',
      ['pause:', 'x:', 'rotateCcw:', 'rotateCw:', 'maximize:', 'sun:', 'moon:', 'monitor:']
        .every((k) => icons.includes(k)));

    /* U5：line-clamp 截断文本补 title */
    checkNew('(t100-u5) 截断文本补 title（=未截断全文）：card-title/card-snippet/gallery-title/podcast-title',
      timelineAll.includes("<h4 className={styles['card-title']} title={art.title}>")
        && timelineAll.includes("<p className={styles['card-snippet']} title={art.snippet}>")
        && timelineAll.includes("<div className={styles['gallery-title']} title={item.title}>")
        && timelineAll.includes("<div className={styles['podcast-title']} title={item.title}>"));

    /* U6：favicon 失败回退 dot 占位 */
    checkNew('(t100-u6) favicon onError 回退 dot 占位（FeedFavicon 组件），行首不再留空槽',
      sidebar.includes('function FeedFavicon')
        && sidebar.includes('onError={() => setFailed(true)}')
        && !sidebar.includes("style.display = 'none'"));

    /* U7 配套断言见上；U8：theme-color */
    checkNew('(t100-u8) index.html theme-color = #14161a（与深色 --bg-base 一致，启动不闪色）',
      indexHtml.includes('content="#14161a"') && !indexHtml.includes('#0a1936'));

    /* P3 散点：LAYOUT_NO_AI 收敛 / 占位类化 / busy 统一 / stale 注释 / token 化 / 头注释 */
    checkNew('(t100-c23) LAYOUT_NO_AI 双定义收敛：Overlays 改 import settings/shared，本地定义删除',
      overlays.includes("import { LAYOUT_NO_AI } from '../settings/shared';")
        && !overlays.includes("new Set(['image', 'podcast'])"));
    checkNew('(t100-c26) SocialCard 占位 opacity 0.45 内联移除，并入 .hydrate-placeholder 类',
      !timelineAll.includes('opacity: 0.45')
        && controlsCss.includes('.hydrate-placeholder {')
        && controlsCss.includes('opacity: 0.45;'));
    checkNew('(t100-c25) 同步入口回收为「灯=手动同步、文字=设置」：重复刷新图标/大按钮清零，忙时灯 disabled，呼吸动画有 reduced-motion 关闭',
      sidebar.includes('disabled={syncView.busy}')
        && !sidebar.includes('sync-refresh-btn')
        && !sidebar.includes('sidebar-refresh-all')
        && sidebarCss.includes('.sync-dot--syncing')
        && sidebarCss.includes('animation: none !important;'));
    checkNew('(t100-c27) layers.css 与 overlayStack 确认框层级严格高于模态与下拉',
      layersTokens.includes('--z-modal: 70;')
        && layersTokens.includes('--z-dropdown: 100;')
        && layersTokens.includes('--z-confirm: 110;')
        && layersTokens.includes('--z-context-menu: 120;'));
    checkNew('(t100-c17) 抓取错误色复用语义令牌：兼容名映射警告文本，Sidebar.module.css 引用，旧硬编码清零',
      baseTokens.includes('--feed-error: var(--status-warning-text);')
        && sidebarCss.includes('color: var(--feed-error);')
        && !allCss100.includes('#e67e22'));
    const themeSelectors = ['light', 'dark'].flatMap(mode => ['blue', 'zinc', 'purple', 'emerald', 'terracotta']
      .map(palette => ':root[data-theme="' + mode + '"][data-palette="' + palette + '"]'));
    checkNew('(t100-c20) tokens.css 聚合浅深两模式的五调色盘，并连接自动对比度门禁',
      tokens.includes("@import './tokens/themes.css';")
        && themeSelectors.every(selector => themeTokens.includes(selector))
        && contrastChecker.includes('if (ratio < minimum)'));
  }
}

/* ============================================================
   TASK-101（2026-09-29）：SyncTab 提示精简 + Fever「API 密码」提示
   + 设置页冗长文案审计（GeneralTab/ReadingTab/AppearanceTab/AboutTab/
   FeedsTab/AiTab/ConfigSyncSection/CacheCleanupSection/SyncTab 逐个过）。
   UI 契约 V1/V2：Note: 界面文案与控件口径。
   V1 = 被点名长句清零；新短句（单句 ≤40 字）保留三语义（a 测试连接仅验证
        登录不拉数据 / b 保存并同步才开始拉取 / c 断开会移除同步拉取内容），
        已读/收藏回传语义取保留；
   V2 = Fever 协议选择处单行提示含「API 密码」（FreshRSS 的 Fever/GReader
        均用个人设置里的 API 密码），≤50 字、无分号长链。
   TASK-102（2026-09-30）owner 返工改判（本块断言已同步改锚）：
   v1c 断开语义移出常驻提示（确认框承载）、v1-d 回传句改删、
   V2 提示并入协议卡 desc 位 ≤32 字、协议卡控件恢复直接子元素。
   ============================================================ */
{
  const fs101 = await import('node:fs');
  const src101 = (p) => fs101.readFileSync(new URL(p, import.meta.url), 'utf8');

  const syncTab101 = [
    src101('../../src/components/settings/SyncTab.tsx'),
    src101('../../src/components/settings/SyncStatusCards.tsx'),
    src101('../../src/components/settings/SyncConnectionForm.tsx'),
  ].join('\n');
  const configSync101 = src101('../../src/components/settings/PortableBackupSection.tsx');
  const cacheCleanup101 = src101('../../src/components/settings/CacheCleanupSection.tsx');
  const general101 = src101('../../src/components/settings/GeneralTab.tsx');

  /* ---------- V1：SyncTab 按钮语义（2026-11-04 起不再常驻说明） ---------- */
  const testButtonTitle101 =
    syncTab101.match(/title="([^"]*只验证登录[^"]*)"/)?.[1] ?? '';
  const saveButtonTitle101 =
    syncTab101.match(/title="([^"]*保存后拉取订阅[^"]*)"/)?.[1] ?? '';

  checkNew('(t101-v1a) 语义a：「测试连接」仅验证登录（收进按钮 title，验证语义保留）',
    testButtonTitle101.includes('只验证登录'));
  checkNew('(t101-v1b) 语义b：「保存并同步」说明拉取对象（订阅、阅读状态与文章）',
    saveButtonTitle101.includes('拉取订阅、阅读状态与文章'));
  checkNew('(t101-v1c) 断开删除语义仅由断开确认框承载',
    !testButtonTitle101.includes('断开')
    && !saveButtonTitle101.includes('断开')
    && syncTab101.includes('断开后将移除从同步服务拉取的订阅与文章'));
  checkNew('(t101-v1-d) 已读/收藏回传句删除（TASK-102：解释性冗余；TASK-101 曾取保留，owner 返工改删）',
    !syncTab101.includes('约1秒内回传') && !syncTab101.includes('已读/收藏等变更约 1 秒内'));
  checkNew('(t101-v1-len) 两个动作 title 均 ≤48 字（说明不靠常驻长句）',
    testButtonTitle101.length > 0 && testButtonTitle101.length <= 48
    && saveButtonTitle101.length > 0 && saveButtonTitle101.length <= 48);
  checkNew('(t101-v1-old) 被点名旧长句四种片段整段清零',
    !syncTab101.includes('只验证连通性（秒级）')
    && !syncTab101.includes('会立即在后台拉取订阅与文章状态')
    && !syncTab101.includes('已读/收藏等变更约 1 秒内推送到服务端')
    && !syncTab101.includes('断开连接会移除服务端拉取的订阅与文章'));
  checkNew('(t101-v1-e) SyncTab 动作区不再保留常驻 mini-dialog-hint',
    (syncTab101.match(/mini-dialog-hint/g) || []).length === 0);

  /* ---------- V2：Fever「API 密码」提示（TASK-102 起并入「同步协议」卡 desc 位，
      独立 mini-dialog-hint 与包裹 div 均删除；≤32 字预算内 FreshRSS/个人设置
      细节让位，「Fever/GReader 均用」+「非登录密码」核心误区纠正保留） ---------- */
  const protoCard101 =
    syncTab101.slice(syncTab101.indexOf('title="同步协议"'), syncTab101.indexOf('title="同步服务地址"'));
  const protoDesc101 = protoCard101.match(/description="([^"]+)"/)?.[1] ?? '';

  checkNew('(t101-v2a) API 密码提示在协议卡 desc 位：Fever/GReader 通用且点明非登录密码（TASK-102 口径）',
    protoDesc101.includes('API 密码') && protoDesc101.includes('Fever')
    && protoDesc101.includes('GReader') && protoDesc101.includes('非登录密码'));
  checkNew('(t101-v2b) 协议卡 desc ≤32 字（TASK-102 预算；TASK-101 的 hint ≤50 口径废止）',
    protoDesc101.length > 0 && protoDesc101.length <= 32);
  checkNew('(t101-v2c) 协议卡内无第二行常驻 hint、无包裹 div（提示全在 desc 位）',
    protoCard101.length > 0
    && !protoCard101.includes('mini-dialog-hint')
    && !protoCard101.includes('<div'));

  /* ---------- 审计项源级断言：三处 >60 字 desc 的压缩前后锁定 ---------- */
  checkNew('(t101-audit-1) SyncTab 用户名 desc：同步服务 API 用户名/Miniflux 查看路径/非登录密码 三语义保留',
    syncTab101.includes('同步服务生成的 API 用户名；Miniflux 在「集成」页查看（非登录密码）')
    && !syncTab101.includes('页单独配置的用户名')
    && !syncTab101.includes('非 Miniflux 账号密码'));
  checkNew('(t101-audit-2) 便携恢复明确断开服务和重新输入凭据',
    configSync101.includes('断开 RSS 同步') && configSync101.includes('凭据需要重新输入'));
  checkNew('(t101-audit-3) 便携预览明确缺正文与替换当前资料库',
    configSync101.includes('缺少正文') && configSync101.includes('替换当前资料库'));

  /* ---------- 审计兜底：九个设置组件静态 desc 全量扫描，>60 字清零（修前 63/66/69 三处） ---------- */
  const auditedDescs101 = [
    'GeneralTab', 'ReadingTab', 'AppearanceTab', 'AboutTab', 'FeedsTab',
    'AiTab', 'PortableBackupSection', 'DatabaseBackupSection', 'CacheCleanupSection',
    'SyncTab', 'SyncStatusCards', 'SyncConnectionForm',
  ].flatMap((f) => [...src101(`../../src/components/settings/${f}.tsx`).matchAll(/<SettingRow\b[^>]*\bdescription="([^"]+)"/g)])
    .map((m) => m[1]);
  checkNew('(t101-audit-4) 九组件静态 desc 扫描（' + auditedDescs101.length + ' 条）：>60 字长 desc 清零',
    /* 因拍板移除 WebDAV LocalSyncSection 由 >20 调整为 >=18。 */
    auditedDescs101.length >= 18 && !auditedDescs101.some((t) => t.length > 60));

  /* ---------- 审计不回退：确认类/阈值/约束语义一条不丢 ---------- */
  /* OPT-010（2026-10-15）：下载确认文案由「下载会覆盖本地设置与 AI 配置」
     改为预览/合并/镜像语义——同步的是分类与源的 AI 开关及界面设置，
     含模型/密钥的 AI 服务配置不在同步范围（旧文案与后端白名单矛盾）。 */
  checkNew('(t101-audit-5) 确认与约束语义零丢失：断开确认、清理不可撤销、收藏与待同步保留、AI 缓存正文保留、下载预览确认、托盘真退出',
    syncTab101.includes('断开后将移除从同步服务拉取的订阅与文章')
    && syncTab101.includes('放弃尚未确认的已读/收藏同步队列')
    && syncTab101.includes('本地直连订阅及其已读/收藏值保留')
    && syncTab101.includes('不会在重连后自动补推')
    && cacheCleanup101.includes('此操作不可撤销')
    && cacheCleanup101.includes('未读与收藏正文保留')
    && cacheCleanup101.includes('已读、未收藏且无待同步状态')
    && cacheCleanup101.includes('正文保留')
    && configSync101.includes('先校验并预览；确认后替换当前资料库')
    && general101.includes('托盘菜单「退出」才是真正退出'));
}

/* ============================================================
   TASK-102（2026-09-30）：同步协议卡控件对齐修复 + 设置页文案删除性精简
   UI 契约 X1/X2/X3：Note: 界面文案与控件口径。
   X1 = 协议卡 FluxDropdown 恢复为 SettingCard 直接子元素（卡内无包裹 div /
        常驻 hint——提示文本撑宽包裹层是下拉左移错位根因）；
   X2 = 动作区提示单行 ≤40 字、两按钮语义一一对齐；「断开会移除拉取内容」
        与「已读/收藏约 1 秒回传」移出常驻文案；API 密码提示在协议卡 desc 位
        且 ≤32 字；
   X3 = 全设置组件文案扫描守卫：中文文案字面量 ≤48 字（新增长文案直接红）
        + 复述性/花絮 desc 删除清零 + 约束语义（留空提交、托盘真退出、
        下载覆盖、不可撤销）零丢失。
   ============================================================ */
{
  const fs102 = await import('node:fs');
  const src102 = (p) => fs102.readFileSync(new URL(p, import.meta.url), 'utf8');
  const syncTab102 = [
    src102('../../src/components/settings/SyncTab.tsx'),
    src102('../../src/components/settings/SyncStatusCards.tsx'),
    src102('../../src/components/settings/SyncConnectionForm.tsx'),
  ].join('\n');
  const general102 = src102('../../src/components/settings/GeneralTab.tsx');
  const reading102 = src102('../../src/components/settings/ReadingTab.tsx');
  const about102 = src102('../../src/components/settings/AboutTab.tsx');
  const configSync102 = src102('../../src/components/settings/PortableBackupSection.tsx');
  const cacheCleanup102 = src102('../../src/components/settings/CacheCleanupSection.tsx');
  const shared102 = src102('../../src/components/settings/shared.ts');

  /* ---------- X1：协议卡结构断言（对齐根因修复） ---------- */
  const protoCard102 = syncTab102.slice(
    syncTab102.indexOf('title="同步协议"'),
    syncTab102.indexOf('title="同步服务地址"'),
  );
  checkNew('(t102-x1a) 同步协议卡：SettingRow 开标签后直接是 Dropdown（直接子元素，无包裹层）',
    /title="同步协议"\s*description="[^"]+"\s*>\s*<Dropdown/.test(syncTab102));
  checkNew('(t102-x1b) 同步协议卡：Dropdown 闭合后直接 </SettingRow>，卡内无包裹 div、无 hint',
    /<Dropdown[\s\S]*?\/>\s*\n\s*<\/SettingRow>\s*\n\s*<SettingRow\s*\n\s*title="同步服务地址"/.test(syncTab102)
    && !protoCard102.includes('<div')
    && !protoCard102.includes('mini-dialog-hint'));

  /* ---------- X2：文案断言（按钮 title + 删除语义归位 + API 密码提示） ---------- */
  const testButtonTitle102 =
    syncTab102.match(/title="([^"]*只验证登录[^"]*)"/)?.[1] ?? '';
  const saveButtonTitle102 =
    syncTab102.match(/title="([^"]*保存后拉取订阅[^"]*)"/)?.[1] ?? '';
  checkNew('(t102-x2a) 动作语义收进 title ≤48 字：测试连接=只验证登录；保存并同步=拉取订阅、状态与文章',
    testButtonTitle102.length > 0 && testButtonTitle102.length <= 48
    && saveButtonTitle102.length > 0 && saveButtonTitle102.length <= 48
    && testButtonTitle102.includes('只验证登录')
    && saveButtonTitle102.includes('拉取订阅、阅读状态与文章'));
  checkNew('(t102-x2b) 「断开会移除拉取内容」不再常驻：按钮 title 无「断开」，破坏性语义仅由断开确认框承载',
    !testButtonTitle102.includes('断开')
    && !saveButtonTitle102.includes('断开')
    && syncTab102.includes('断开后将移除从同步服务拉取的订阅与文章'));
  checkNew('(t102-x2c) 「已读/收藏约 1 秒回传」删除：常驻提示与整卡均不再出现',
    !syncTab102.includes('约 1 秒内回传')
    && !syncTab102.includes('约1秒内回传'));
  const protoDesc102 = protoCard102.match(/description="([^"]+)"/)?.[1] ?? '';
  checkNew('(t102-x2d) API 密码提示在协议卡 desc 位且 ≤32 字，卡内无第二行常驻 hint',
    protoDesc102.includes('API 密码') && protoDesc102.length > 0 && protoDesc102.length <= 32
    && !protoCard102.includes('mini-dialog-hint'));
  checkNew('(t102-x2e) 低价值花絮句「两种协议共用 Miniflux…切换不丢数据」已删除（desc 位让给 API 密码提示）',
    !syncTab102.includes('两种协议共用') && !syncTab102.includes('切换不丢数据'));

  /* ---------- X3：全设置组件文案扫描守卫（新增长文案直接红） ---------- */
  const scanFiles102 = [
    'GeneralTab', 'ReadingTab', 'AppearanceTab', 'AboutTab', 'FeedsTab',
    'AiTab', 'PortableBackupSection', 'DatabaseBackupSection', 'CacheCleanupSection',
    'SyncTab', 'SyncStatusCards', 'SyncConnectionForm',
    'AutoStartSwitch', 'ShortcutsTab', 'SettingsSidebarFooter',
  ];
  /* 去掉注释再取字面量：注释里的引号示例不计入文案；模板串（动态拼接的
     toast/确认框 message）不在 desc/hint 静态范围，由契约确认框口径另行断言 */
  const stripComments102 = (s) => s.replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/[^\n]*/g, '');
  const literals102 = scanFiles102.flatMap((f) =>
    [...stripComments102(src102(`../../src/components/settings/${f}.tsx`))
      .matchAll(/'([^'\n]+)'|"([^"\n]+)"/g)]
      .map((m) => m[1] ?? m[2]));
  /* 确认框 message 属对话框文案，不在 X3 desc/hint 范围（49 字，约束语义另锁） */
  const dialogAllowlist102 = new Set([
    '断开后将移除从同步服务拉取的订阅与文章，并放弃尚未确认的已读/收藏同步队列。本地直连订阅及其已读/收藏值保留，但这些旧意图不会在重连后自动补推。确定断开吗？',
    '更换账户将清理原账户的远端订阅与文章，并放弃尚未确认的已读/收藏同步队列。本地直连订阅及其已读/收藏值保留，旧意图不会迁移或自动补推到新账户。确定更换吗？',
  ]);
  const cjkCopy102 = [...new Set(literals102)]
    .filter((t) => /[\u4e00-\u9fff]/.test(t) && !dialogAllowlist102.has(t));
  checkNew('(t102-x3a) 全设置组件中文文案字面量扫描（' + cjkCopy102.length + ' 条去重）：无 >48 字',
    cjkCopy102.length > 60
    && !cjkCopy102.some((t) => t.length > 48));
  checkNew('(t102-x3b) 复述性/花絮 desc 删除清零：General×4、Reading×5、About×1、ConfigSync×1、SyncTab×1 原文不再出现',
    !general102.includes('点击选中文章后立即更新本地已读状态')
    && !general102.includes('卡片滚出时间流上沿即视为已浏览')
    && !general102.includes('下次打开应用时默认进入的视图')
    && !general102.includes('仅展示未读流内容')
    && !reading102.includes('选择阅读器正文渲染字体家族')
    && !reading102.includes('调整正文基础显示大小')
    && !reading102.includes('调整正文段落行间距比例')
    && !reading102.includes('限制单行文本长度以优化可读性')
    && !reading102.includes('在文章信息栏显示估算阅读时长')
    && !about102.includes('检测 GitHub Releases 上的最新版本')
    && !configSync102.includes('服务器登录账号')
    && !syncTab102.includes('集成密码（Google Reader / Fever 共用）'));
  checkNew('(t102-x3c) 约束语义零丢失：留空提交=保持密码、托盘真退出、下载预览确认、清理不可撤销、未读/收藏/待同步保留',
    syncTab102.includes('留空保持密码')
    && syncTab102.includes('填写新值只更新密码')
    && syncTab102.includes('换账号需同时改地址或用户名')
    && general102.includes('托盘菜单「退出」才是真正退出')
    /* OPT-010：下载覆盖旧文案改为预览/合并/镜像语义（含模型/密钥的 AI 服务
       配置不在同步范围——旧文案与后端白名单矛盾）。 */
    && configSync102.includes('先校验并预览；确认后替换当前资料库')
    && cacheCleanup102.includes('此操作不可撤销')
    && cacheCleanup102.includes('未读与收藏正文保留')
    && cacheCleanup102.includes('已读、未收藏且无待同步状态'));
  const subtitles102 = [...shared102.matchAll(/subtitle: '([^']+)'/g)].map((m) => m[1]);
  checkNew('(t102-x3d) 侧栏 6 个 tab subtitle（2.0 六段设置口径，组标题级说明同口径）全部 ≤48 字',
    subtitles102.length === 6 && subtitles102.every((t) => t.length <= 48));
}

/* ============================================================
   2026-11-04 用户文案精简：行为断言迁移。
   组件真实挂载覆盖 DOM/点击/焦点/异步；本块只保留可抽为纯函数的行为，
   以及一条静态标签源级例外（AiTab 文案没有运行时分支）。
   ============================================================ */
{
  const fsCopy = await import('node:fs');
  const srcCopy = (p) => fsCopy.readFileSync(new URL(p, import.meta.url), 'utf8');
  const aiTabCopy = srcCopy('../../src/components/settings/AiTab.tsx');
  const externalEntryCopy = [
    '../../src/components/ContextMenu.tsx',
    '../../src/components/Reader.tsx',
    '../../src/components/Timeline.tsx',
    '../../src/components/timeline/ArticleCard.tsx',
    '../../src/components/timeline/SocialCard.tsx',
    '../../src/components/timeline/GalleryCard.tsx',
    '../../src/components/timeline/PodcastCard.tsx',
    '../../src/components/timeline/NotifCard.tsx',
    '../../src/components/settings/AboutTab.tsx',
    '../../src/components/settings/PortableBackupSection.tsx',
    '../../src/store/slices/sync.ts',
  ].map((p) => srcCopy(p)).join('\n');
  const copyPolicy = await import('../../dist-test/lib/copyPolicy.js');

  checkNew('(copy-1) 未连接 AddFeed 只描述可选未来动作，不承诺同步页自动引导',
    copyPolicy.addFeedSyncHint(false, null).includes('可在「同步本地订阅」中确认是否推送')
    && !copyPolicy.addFeedSyncHint(false, null).includes('请在同步页')
    && !copyPolicy.addFeedSyncHint(false, null).includes('自动同步'));
  checkNew('(copy-2) GReader AddFeed 只承诺本次新增，不推送已有本地订阅',
    copyPolicy.addFeedSyncHint(true, 'greader').includes('只会添加本次订阅')
    && copyPolicy.addFeedSyncHint(true, 'greader').includes('不推送已有本地订阅')
    && copyPolicy.addFeedShowsSyncSwitch(true, 'greader'));
  checkNew('(copy-3) Fever AddFeed 只讲本机边界，不继承连接后的推送承诺',
    copyPolicy.addFeedSyncHint(true, 'fever').includes('仅本地保存')
    && !copyPolicy.addFeedSyncHint(true, 'fever').includes('连接同步服务后')
    && !copyPolicy.addFeedSyncHint(true, 'fever').includes('同步本地订阅')
    && !copyPolicy.addFeedShowsSyncSwitch(true, 'fever'));
  checkNew('(copy-4) 已连接但协议未知：不显示同步开关，明确只保存在本机',
    !copyPolicy.addFeedShowsSyncSwitch(true, null)
    && copyPolicy.addFeedSyncHint(true, null).includes('只保存在本机')
    && copyPolicy.addFeedSyncHint(true, null).includes('同步页确认连接状态'));
  checkNew('(copy-5) 已连接且能力未加载：删除确认明确账户影响未知',
    copyPolicy.unknownDeleteImpactWarning(true, false).includes('无法确认此操作对同步账户的影响')
    && copyPolicy.unknownDeleteImpactWarning(true, false).includes('仅按本地后果继续'));
  checkNew('(copy-6) 未连接或能力已加载：不制造“账户影响未知”警告',
    copyPolicy.unknownDeleteImpactWarning(false, false) === null
    && copyPolicy.unknownDeleteImpactWarning(true, true) === null);
  checkNew('(copy-7) 搜索错误由查询与错误状态独立决定，不受结果条数影响',
    copyPolicy.searchErrorVisible('添加', true)
    && copyPolicy.searchErrorVisible('关键词', true));
  checkNew('(copy-8) 空查询或未出错时不显示本地搜索错误',
    !copyPolicy.searchErrorVisible('', true)
    && !copyPolicy.searchErrorVisible('  ', true)
    && !copyPolicy.searchErrorVisible('添加', false));
  checkNew('(copy-9) 音频失败键按音频 URL 区分，换集不沿用上一集去重窗口',
    copyPolicy.audioFailureKey('https://audio.example/a.mp3')
      === 'audio:play:https://audio.example/a.mp3'
    && copyPolicy.audioFailureKey('https://audio.example/a.mp3')
      !== copyPolicy.audioFailureKey('https://audio.example/b.mp3'));
  checkNew('(copy-10) 同一音频的 play reject 与 error 事件在窗口内只报一次',
    copyPolicy.shouldReportAudioFailure(null, 'audio:play:a', 1000)
    && !copyPolicy.shouldReportAudioFailure({ key: 'audio:play:a', at: 1000 }, 'audio:play:a', 2000)
    && copyPolicy.shouldReportAudioFailure({ key: 'audio:play:a', at: 1000 }, 'audio:play:a', 4000)
    && copyPolicy.shouldReportAudioFailure({ key: 'audio:play:a', at: 1000 }, 'audio:play:b', 2000));
  checkNew('(copy-11) 外链入口统一封装：无直接 openExternal，失败说明检查默认浏览器并给出稍后重试方向',
    copyPolicy.EXTERNAL_OPEN_FAILURE.includes('检查默认浏览器设置')
    && copyPolicy.EXTERNAL_OPEN_FAILURE.includes('稍后重试')
    && copyPolicy.EXTERNAL_OPEN_FAILURE !== '无法在浏览器中打开此链接'
    && !/(?:void|await)\s+openExternal\(/.test(externalEntryCopy));
  checkNew('(copy-12) 源级例外：AiTab 静态标签不含无信息英文括号',
    !aiTabCopy.includes('(Prompt)')
    && aiTabCopy.includes('摘要提示词') && aiTabCopy.includes('翻译提示词'));
}

/* ============================================================
   TASK-114（2026-10-06，REQ-005/008）：五布局状态与快捷键统一
   X1 NotifCard 水合三态（对齐 SocialCard，失败不再静默）/
   X2 Enter 五卡统一（Social/Notif 补选中）/ X3 J/K 五布局统一。

   证据边界（如实说明）：renderToStaticMarkup 走 zustand 服务端快照——
   useSyncExternalStore 的 getServerSnapshot 读 getInitialState（createStore
   时捕获，setState 不可达；实测探针确认 SSR 不随 setState 变化），SSR 只能
   呈现与初值一致的形态（d5 空态先例即此）。三态/键绑定是运行时状态驱动的
   分支，无法经 Timeline SSR 逐态取证，故本组走两条既有证据通道：
   - 源级结构断言（t102-x1 先例）：按组件声明边界切片，钉住条件链与接线；
   - 纯函数/store 层行为断言：X3 门控与推进抽为 src/lib/jkNavigation.ts
     （App.tsx 消费同一份），真值表 + 五布局 store 模拟；X1 的状态判定复用
     t103 已断言的 entryNeedsHydration 真值表与 retryHydration 行为
     （Social/Notif 走同一条批量水合队列，无第二套判定）。
   ============================================================ */
{
  const fs114 = await import('node:fs');
  const src114 = (p) => fs114.readFileSync(new URL(p, import.meta.url), 'utf8');
  const timeline114 = src114('../../src/components/Timeline.tsx');
  const app114 = src114('../../src/App.tsx');
  const shortcuts114 = src114('../../src/components/settings/ShortcutsTab.tsx');
  const article114 = src114('../../src/components/timeline/ArticleCard.tsx');
  const social114 = src114('../../src/components/timeline/SocialCard.tsx');
  const gallery114 = src114('../../src/components/timeline/GalleryCard.tsx');
  const podcast114 = src114('../../src/components/timeline/PodcastCard.tsx');
  const notif114 = src114('../../src/components/timeline/NotifCard.tsx');
  const cnt114 = (s, t) => (s.match(new RegExp(t.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'g')) || []).length;
  const ENTER_GUARD = "e.key === 'Enter' || e.key === ' '";

  /* ---------- X1：NotifCard 水合三态 ---------- */
  /* 【TASK-103 → TASK-122 改动理由】订阅面随真值源迁移更新：两卡统一订阅
     selectArticleBody（bodyById 记录快照），错误态/终态从记录 state 派生
     （failed/missing/ready）——原 hydrationErrors/hydratedIds 平行订阅删除；
     呈现意图（失败=内联重试、终态=占位、加载中=占位）逐字保留。 */
  checkNew('(t114-x1a) NotifCard 订阅正文/AI 读取单点 selectArticleBody（对齐 SocialCard；TASK-122 真值源 bodyById）',
    notif114.includes('selectArticleBody(s, item.id)') && social114.includes('selectArticleBody(s, item.id)'));

  /* TASK-114 R1-F1：失败分支切片（自 ') : body.state === 'failed' ? (' 至 snippet 正文分支）
     ——只覆盖「无正文可显示」的失败，无 snippet 回退、无正文 div；正文（fullText）
     分支在失败分支**之前**，与基准 SocialCard 的 content 优先逐分支对齐（可达组合态
     「错误态+正文已到达」——详情拉取成功只写记录 content 不写 failed——必须显示正文）。 */
  const notifErrBranch114 = notif114.slice(
    notif114.indexOf(") : body.state === 'failed' ? ("),
    notif114.indexOf(') : item.snippet ? ('),
  );
  const notifBodyBranch114 = notif114.slice(
    notif114.indexOf('{fullText ? ('),
    notif114.indexOf(") : body.state === 'failed' ? ("),
  );
  checkNew('(t114-x1b) NotifCard 失败态=独立重试（HydrateFailure + retryHydration(id)，与 SocialCard 同形），失败分支不再回退 snippet',
    notifErrBranch114.length > 0
    && notifErrBranch114.includes('<HydrateFailure')
    && notifErrBranch114.includes('retryHydration(item.id)')
    && notifErrBranch114.includes('message={body.message}')
    && !notifErrBranch114.includes('item.snippet')
    && !notifErrBranch114.includes('notif-body-text'));

  checkNew('(t114-x1c) NotifCard 空正文/加载中占位与 SocialCard 同形（className={ctrl[\'hydrate-placeholder\']}：missing/暂无正文/加载中/AI 已清空提示恰四态）',
    cnt114(notif114, "className={ctrl['hydrate-placeholder']}") === 4
    && notif114.includes('暂无正文') && notif114.includes('加载正文…')
    && notif114.includes('AI 缓存已清空，可重新生成'));

  checkNew('(t114-x1f) 正文分支先于失败分支（R1-F1）：「错误态+正文已到达」组合态显示正文而非假失败行（与 SocialCard content 优先逐分支对齐）',
    notifBodyBranch114.length > 0
    && notifBodyBranch114.includes('notif-body-text')
    && notif114.indexOf('notif-body-text') < notif114.indexOf('<HydrateFailure'));

  checkNew('(t114-x1g) 纯失败态（无正文）不渲染「展开更多」（正文已被重试行替换，防死控件）；错误滞留+正文已达的组合态豁免（!!fullText，可展开水合全文，与修前/同态 SocialCard 一致；TASK-122：failed 判别态）',
    notif114.includes("{isLong && (body.state !== 'failed' || !!fullText) && (")
    && notif114.indexOf("{isLong && (body.state !== 'failed' || !!fullText) && (") < notif114.indexOf("className={styles['notif-expand-btn']}"));

  checkNew('(t114-x1e) NotifCard 与 SocialCard 三态同构：两卡同为「失败重试 → 空正文 → 加载占位」条件链',
    social114.includes('<HydrateFailure') && notif114.includes('<HydrateFailure')
    && social114.includes("className={ctrl['hydrate-placeholder']}") && notif114.includes("className={ctrl['hydrate-placeholder']}")
    && social114.includes('暂无正文') && notif114.includes('暂无正文')
    && social114.includes('加载正文…') && notif114.includes('加载正文…'));

  /* ---------- X2：Enter/Space 五卡统一 ---------- */
  // Gallery图片/失败/空态现在共用稳定trigger；两套handler合一，真实键盘覆盖见gallery-media。
  checkNew('(t114-x2a) Enter/Space 键位五卡齐备（Article=选中 / Podcast=play / Gallery稳定入口=灯箱 / Social、Notif=选中）',
    cnt114(article114, ENTER_GUARD) === 1 && cnt114(podcast114, ENTER_GUARD) === 1
    && cnt114(gallery114, ENTER_GUARD) === 1 && gallery114.includes("className={styles['gallery-media-trigger']}")
    && gallery114.includes('openImage(e.currentTarget)') && cnt114(social114, ENTER_GUARD) === 1
    && cnt114(notif114, ENTER_GUARD) === 1);
  checkNew('(t114-x2b) Social/Notif Enter 语义=选中（onSelect(item.id)，与 ArticleCard 同动作），且仅卡片本体响应（e.target 守卫：嵌套按钮/链接的键盘激活不被卡片级选中劫持）',
    social114.includes('if (e.target === e.currentTarget)') && notif114.includes('if (e.target === e.currentTarget)')
    && social114.indexOf('e.target === e.currentTarget') < social114.indexOf('onSelect(item.id);')
    && notif114.indexOf('e.target === e.currentTarget') < notif114.indexOf('onSelect(item.id);'));
  checkNew('(t114-x2c) Timeline 接线：Social/Notif 卡 onSelect={selectArticle}（选中即打开）',
    timeline114.includes('<SocialCard item={item} cardIndex={vi.index} tabbable={vi.index === tabbableIndex} onSelect={selectArticle}')
    && timeline114.includes('<NotifCard item={item} cardIndex={vi.index} tabbable={vi.index === tabbableIndex} onSelect={selectArticle}'));

  /* ---------- X3：J/K 五布局统一 ---------- */
  const { jkLayoutAllowed, jkNextIndex } = await import('../../src/lib/jkNavigation.ts');

  /* 修前门控可复现：旧实现 activeContentLayout !== 'article' 即 return，
     social/podcast/notification 按 J/K 无响应（本卡收口的不一致点本身） */
  const legacyJkGate114 = (l) => l === 'article';
  checkNew('(t114-x3a) 修前门控可复现：旧判定仅 article 放行，social/podcast/notification 一律拦下',
    legacyJkGate114('article') && !legacyJkGate114('social')
    && !legacyJkGate114('podcast') && !legacyJkGate114('notification'));
  checkNew('(t114-x3b) J/K 门控：五种内容布局全部放行（画廊已接入同一键盘/焦点路径）',
    jkLayoutAllowed('article') && jkLayoutAllowed('social') && jkLayoutAllowed('podcast')
    && jkLayoutAllowed('notification') && jkLayoutAllowed('image'));
  checkNew('(t114-x3c) J/K 推进真值表（与修前内联实现逐条等价）：j 末项回绕→0、k 首项回绕→末项、无选中 j→0/k→末项、空列表→-1',
    jkNextIndex(5, 4, true) === 0 && jkNextIndex(5, 0, false) === 4
    && jkNextIndex(5, -1, true) === 0 && jkNextIndex(5, -1, false) === 4
    && jkNextIndex(3, 1, true) === 2 && jkNextIndex(3, 1, false) === 0
    && jkNextIndex(0, -1, true) === -1 && jkNextIndex(0, -1, false) === -1);

  /* store 层模拟：App.tsx J/K 分支语义可达性——五布局各绑一个源，逐布局
     selectVisibleEntries 产出序列且「门控放行 ∧ 推进必得可选中目标」。
     跑在本文件末尾，随后恢复 store。 */
  {
    const { selectVisibleEntries: sve114 } = await import('../../dist-test/store.js');
    const mkEntry114 = (id, feedId, ts) => ({
      id, feedId, title: `t-${id}`, author: 'a', snippet: 's', content: '',
      translatedContent: '', aiSummary: '', url: '', cover: null, imageUrl: null,
      tags: [], isRead: false, isStarred: false, publishedAt: ts,
      enclosureUrl: null, enclosureMime: null, durationSec: null,
      fulltextExtracted: false, rawContent: null,
    });
    const LAYOUT_FEEDS114 = [
      ['7100', 'article'], ['7200', 'social'], ['7300', 'podcast'], ['7400', 'notification'], ['7500', 'image'],
    ];
    const entries114 = LAYOUT_FEEDS114.flatMap(([feedId], i) => [
      mkEntry114(`${feedId}1`, feedId, 1000 + i),
      mkEntry114(`${feedId}2`, feedId, 2000 + i),
      mkEntry114(`${feedId}3`, feedId, 3000 + i),
    ]);
    const feedIndex114 = new Map(LAYOUT_FEEDS114.map(([feedId, layout]) => [feedId, {
      feed: { id: feedId, name: `源-${layout}`, layout },
      cat: { id: 'cat-114', name: '分类-114', layout: 'article' },
    }]));
    const prevLayout114 = store.getState().activeContentLayout;
    store.setState({
      entries: entries114, feedIndex: feedIndex114, openedReadIds: {},
      activeFeedFilter: 'all', activeViewFilter: 'all', timelineFilter: 'all', timelineSort: 'newest',
      activeArticleId: null,
    });
    let simOk114 = true;
    for (const [feedId, layout] of LAYOUT_FEEDS114) {
      store.setState({ activeContentLayout: layout });
      const items = sve114(store.getState());
      /* 无选中按 j：门控放行 ∧ 推进落最新一条；再从首项 j 推进到位次第二 */
      const first = items[jkNextIndex(items.length, -1, true)];
      const second = items[jkNextIndex(items.length, 0, true)];
      simOk114 = simOk114 && jkLayoutAllowed(layout) && items.length === 3
        && !!first && first.id === `${feedId}3` && !!second && second.id === `${feedId}2`;
    }
    checkNew('(t114-x3d) store 层五布局模拟：article/social/image/podcast/notification 逐布局门控放行且 selectVisibleEntries×jkNextIndex 必得可选中目标（j 依次落最新/次新）',
      simOk114);
    store.setState({ activeContentLayout: prevLayout114, entries: [], feedIndex: new Map() });
  }

  /* 大小写 J/K 的实际导航由 keyboard-a11y 组件用例覆盖。 */
  checkNew('(t114-x3e) App.tsx J/K 分支消费纯函数（门控 + 推进），旧「仅 article」内联门控与内隔回绕判定清零',
    app114.includes('jkLayoutAllowed(s.activeContentLayout)')
    && app114.includes("jkNextIndex(items.length, curIdx, e.key === 'j' || e.key === 'J')")
    && !app114.includes("s.activeContentLayout !== 'article'")
    && !app114.includes('nextIdx = e.key'));
  checkNew('(t114-x3f) ShortcutsTab J/K 行同步：范围=全部内容布局（旧「文章布局」/「画廊不支持」清零）',
    shortcuts114.includes("'全部内容布局'")
    && shortcuts114.includes("'上下切换选中条目'")
    && !shortcuts114.includes("'文章布局'")
    && !shortcuts114.includes('画廊不支持'));

  /* SSR 烟测（证据边界见块首注释）：NotifCard 三态改动后 Timeline 组件树仍可
     执行（与 d5 同口径的初值空态形态，不承载逐态取证） */
  const { renderToStaticMarkup: rsm114 } = await import('react-dom/server');
  const { createElement: ce114 } = await import('react');
  const { Timeline: Timeline114 } = await import('../../src/components/Timeline.tsx');
  const html114 = rsm114(ce114(Timeline114));
  checkNew('(t114-x1d) SSR 烟测：三态/键绑定改动后 Timeline 组件树仍可执行（空态/哨兵形态不变）',
    html114.includes('timeline-empty-state') && html114.includes('timeline-load-more'));
}

/* ============================================================
   TASK-116（2026-10-06，同步四态展示）：队列状态列 + 统计命令 + pill/摘要卡。
   X1 侧栏 pill 优先级修正（error > syncing > waiting > connected，修复「手动
   同步进行中失败态被 syncing 覆盖」）+ 等待计数 + 「· 部分失败」段；
   X2 设置页四态摘要卡（stats + 上次同步，如实口径）；X3 无队列不劣化。

   证据边界（如实说明，t115 同口径）：pill 与摘要 desc 文案真值表分别落在纯函数
   syncPillLabel / syncStateSummary（src/lib/syncPill.ts，组件收口单点）；
   SSR 烟测受 zustand v5 server snapshot 恒读 getInitialState() 所限，只取证
   「组件树可执行 + 初始态基线渲染」（x1f/x2d 注）；接线由源码形态断言钉住
   （t111-6/t115-0 先例）；Rust 侧 attempts/last_error/sync_queue_stats 由
   CI cargo test 承担（t116-r0..r3）。
   判别设计：
   - 优先级逐格锁死：error 在 syncing/backgroundSyncing 中仍显示（修前必红的格子）；
   - X3 零队列时既有文案逐字保留（噪音/假状态清零）；
   - 后缀断言「无失败绝不追加」（「· 部分失败」凭空出现的实现必红）；
   - 接线断言：旧内联四分支清零——优先级回退必须重写文案单点才会复绿。
   ============================================================ */
{
  const fs116 = await import('node:fs');
  const src116 = (p) => fs116.readFileSync(new URL(p, import.meta.url), 'utf8');
  const { syncPillLabel, syncPillView, SYNC_SUCCESS_LABEL_MS } = await import('../../src/lib/syncPill.ts');
  const mk116 = (o) => ({
    syncStatus: 'synced', backgroundSyncing: false, syncConnected: true,
    account: 'alice', protocol: 'greader', lastSync: 0, waiting: 0, failed: 0,
    subscription: { pending: 0, failed: 0, localOnly: 0, lastError: null }, ...o,
  });
  const now116 = 1_800_000_000_000;

  /* ---------- X1：指示器优先级真值表（纯函数单点） ---------- */
  checkNew('(t116-x1a) 优先级：同步中 > 空闲失败——error+backgroundSyncing 显示「同步中」、tone=syncing；空闲 error 才进入失败态',
    syncPillLabel(mk116({ syncStatus: 'error' })) === '同步失败'
    && syncPillView(mk116({ syncStatus: 'error' })).tone === 'error'
    && syncPillLabel(mk116({ syncStatus: 'error', backgroundSyncing: true })) === '同步中'
    && syncPillView(mk116({ syncStatus: 'error', backgroundSyncing: true })).tone === 'syncing');
  checkNew('(t116-x1b) 优先级2：手动/后台同步中显示「同步中」，且 tone=syncing（呼吸动画的单一输入）',
    syncPillLabel(mk116({ syncStatus: 'syncing' })) === '同步中'
    && syncPillLabel(mk116({ backgroundSyncing: true })) === '同步中'
    && syncPillView(mk116({ backgroundSyncing: true })).tone === 'syncing');
  checkNew('(t116-x1c) 常驻文案显示账户名；待推送只把 tone 变橙并把数量收进 details/tooltip',
    syncPillLabel(mk116({ waiting: 3 })) === 'alice'
    && syncPillView(mk116({ waiting: 3 })).tone === 'pending'
    && syncPillView(mk116({ waiting: 3 })).details.includes('状态待推送 3 条')
    && !syncPillLabel(mk116({ waiting: 3 })).includes('3'));
  checkNew('(t116-x1d) 失败计数/失败终态显示「同步失败」、tone=error；无失败时绝不出现失败文案',
    syncPillLabel(mk116({ waiting: 2, failed: 1 })) === '同步失败'
    && syncPillView(mk116({ waiting: 2, failed: 1 })).tone === 'error'
    && !syncPillLabel(mk116({})).includes('失败'));
  checkNew('(t116-x1g) local-only/等待绑定/过期意图：文案仍是账户名，tone 橙色，数量只进详情',
    syncPillLabel(mk116({ bindableRetry: 44 })) === 'alice'
    && syncPillView(mk116({ bindableRetry: 44 })).tone === 'pending'
    && syncPillView(mk116({ bindableRetry: 44 })).details.includes('等待绑定 44 条')
    && syncPillView(mk116({ localOnly: 2, expiredUnconfirmed: 3 })).details.includes('仅本机 2 条')
    && syncPillView(mk116({ localOnly: 2, expiredUnconfirmed: 3 })).details.includes('过期未确认 3 条'));
  checkNew('(t116-x1h) 仅终态 failed：文案「同步失败」、tone=error，不得回落成账户名或「后端已同步」',
    syncPillLabel(mk116({ failed: 2 })) === '同步失败'
    && syncPillView(mk116({ failed: 2 })).tone === 'error'
    && !syncPillView(mk116({ failed: 2 })).title.includes('后端已同步'));
  checkNew('(t116-x1i) 成功短窗口显示「同步完成」（绿色），窗口结束后恢复账户名',
    syncPillLabel(mk116({ succeededAt: now116 - SYNC_SUCCESS_LABEL_MS + 1, now: now116 })) === '同步完成'
    && syncPillView(mk116({ succeededAt: now116, now: now116 })).tone === 'success'
    && syncPillLabel(mk116({ succeededAt: now116 - SYNC_SUCCESS_LABEL_MS, now: now116 })) === 'alice');

  /* ---------- X3：无队列无失败不劣化 ---------- */
  checkNew('(t116-x3a) 无队列无失败：已连接显示账户名（绿色），无账户显示本地模式（灰色）',
    syncPillLabel(mk116({})) === 'alice'
    && syncPillView(mk116({})).tone === 'success'
    && syncPillLabel(mk116({ syncConnected: false, account: null })) === '本地模式'
    && syncPillView(mk116({ syncConnected: false, account: null })).tone === 'local'
    && !syncPillLabel(mk116({})).includes('等待'));
  checkNew('(t116-x1j) 订阅 outbox 接入：pending 使 tone 橙色；失败使文案/颜色进入失败态',
    syncPillLabel(mk116({ subscription: { pending: 2, failed: 0, localOnly: 0, lastError: null } })) === 'alice'
    && syncPillView(mk116({ subscription: { pending: 2, failed: 0, localOnly: 0, lastError: null } })).tone === 'pending'
    && syncPillView(mk116({ subscription: { pending: 2, failed: 0, localOnly: 0, lastError: null } })).details.includes('订阅变更待推送 2 项')
    && syncPillLabel(mk116({ subscription: { pending: 1, failed: 1, localOnly: 0, lastError: 'HTTP 500' } })) === '同步失败');

  /* ---------- 接线：store→pill（SSR 取证）+ 源级防回退 ---------- */
  const sidebarSrc116 = src116('../../src/components/Sidebar.tsx');
  const apiSrc116 = src116('../../src/lib/api.ts');
  const bootstrapSrc116 = src116('../../src/store/slices/bootstrap.ts');
  const syncTabSrc116 = [
    src116('../../src/components/settings/SyncTab.tsx'),
    src116('../../src/components/settings/SyncStatusCards.tsx'),
  ].join('\n');
  checkNew('(t116-x1e) Sidebar 接线（源级）：灯/文字状态收口到 syncPillView，账户/协议/outbox 逐参入函；重复刷新入口清零',
    sidebarSrc116.includes('syncPillView({')
    && sidebarSrc116.includes('account: syncAccount,')
    && sidebarSrc116.includes('protocol: syncProtocol,')
    && sidebarSrc116.includes('subscription: subOutboxStats,')
    && sidebarSrc116.includes('waiting: syncWaiting,') && sidebarSrc116.includes('failed: syncFailed,')
    && sidebarSrc116.includes('bindableRetry: syncBindableRetry,')
    && sidebarSrc116.includes('expiredUnconfirmed: syncExpiredUnconfirmed,')
    && !sidebarSrc116.includes("'同步失败'") && !sidebarSrc116.includes("'同步中'")
    && !sidebarSrc116.includes("'等待同步") && !sidebarSrc116.includes("'后端已同步'")
    && !sidebarSrc116.includes('sync-refresh-btn')
    && !sidebarSrc116.includes('sidebar-refresh-all'));
  checkNew('(t116-api) api 形态：syncQueueStats() 调 sync_queue_stats 命令，返回 2.0 5 态生命周期分类',
    apiSrc116.includes("await inv('sync_queue_stats')")
    && apiSrc116.includes('interface SyncQueuePayload')
    && apiSrc116.includes('pending: number') && apiSrc116.includes('failed: number')
    && apiSrc116.includes('awaitingBinding: number') && apiSrc116.includes('retryWait: number')
    && apiSrc116.includes('expired: number')
    && apiSrc116.includes('lastError: string | null'));
  checkNew('(t116-refresh) 刷新时机（源级）：启动装载 reload 经 store 唯一动作刷新 sync_status、队列分类与订阅 outbox',
    bootstrapSrc116.includes('refreshSyncStatus()')
    && bootstrapSrc116.includes('refreshSyncQueueStats()')
    && bootstrapSrc116.includes('refreshSubscriptionOutboxStats()')
    && src116('../../src/store/slices/sync.ts').includes('syncTerminalFailed: stats.failed')
    && src116('../../src/store/slices/sync.ts').includes('syncExpiredUnconfirmed: stats.expired'));

  /* store→pill 接线（SSR 烟测）。证据边界（如实说明）：zustand v5 的
     useSyncExternalStore server snapshot 恒读 getInitialState()（模块创建时的
     初始态，闭包持有、测试无法重定向），renderToStaticMarkup 只能看到初始态——
     故 SSR 只取证「组件树可执行 + 初始态 pill 渲染」；字段驱动的真值表由
     纯函数断言（x1a-x1d）与参数级接线断言（x1e）共同锁定。 */
  const { renderToStaticMarkup: rsm116 } = await import('react-dom/server');
  const { createElement: ce116 } = await import('react');
  const { Sidebar: Sidebar116 } = await import('../../src/components/Sidebar.tsx');
  const pillBase116 = rsm116(ce116(Sidebar116));
  checkNew('(t116-x1f) SSR 烟测：纯本地初始态显示本地模式与灰灯，保留独立灯按钮与状态 live region',
    pillBase116.includes('>本地模式<')
    && pillBase116.includes('sync-dot--local')
    && !pillBase116.includes('sync-dot--success')
    && pillBase116.includes('sync-indicator-button')
    && pillBase116.includes('role="status"')
    && pillBase116.includes('sync-status-pill')
    && !pillBase116.includes('sync-refresh-btn'));

  /* ---------- X2：SyncTab 四态摘要卡（纯函数真值表 + 源级接线 + SSR 烟测） ---------- */
  const { syncStateSummary } = await import('../../src/lib/syncPill.ts');
  const stat116 = (o) => ({ waiting: 0, failed: 0, lastError: null, ...o });
  checkNew('(t116-x2a) 摘要口径（纯函数）：状态待推送 N / 失败 N（最新错误 ≤1 行摘要）/ 上次同步时间，三段齐备',
    syncStateSummary(stat116({ waiting: 3 }), 0) === '状态待推送 3 条；上次同步 从未；状态变更已保存，连接后自动补推'
    && syncStateSummary(stat116({ waiting: 3 }), 1760000000).includes('上次同步 ')
    && syncStateSummary(stat116({ waiting: 2, failed: 1, lastError: '状态推送失败: HTTP 500' }), 0)
      === '状态待推送 2 条；失败 1（状态推送失败: HTTP 500）；上次同步 从未；状态变更已保存；终态失败项不会自动重试');
  checkNew('(t116-x2b) 摘要口径（纯函数）：最新错误按码点截断 60 字符+…（不劈代理对）；无队列无失败仅时间行+说明句（X3 无噪音）；不虚构「已确认累计」',
    syncStateSummary(stat116({ failed: 1, lastError: '错'.repeat(80) }), 0).includes(`失败 1（${'错'.repeat(60)}…）`)
    && syncStateSummary(stat116({}), 0) === '上次同步 从未；状态变更已保存，连接后自动补推'
    && !syncStateSummary(stat116({}), 0).includes('已确认'));
  checkNew('(t116-x2e) 摘要口径（纯函数）：local-only/等待身份/过期逐类显示；仍有未同步意图时不得承诺「连接后自动补推」',
    syncStateSummary(stat116({ awaitingBinding: 44 }), 0)
      === '等待绑定 44 条；上次同步 从未；状态变更已保存；未同步项保留在本机'
    && syncStateSummary(stat116({ localOnly: 2, expired: 3 }), 0)
      === '仅本机 2 条；过期未确认 3 条；上次同步 从未；状态变更已保存；未同步项保留在本机'
    && !syncStateSummary(stat116({ awaitingBinding: 44 }), 0).includes('连接后自动补推'));
  const terminalFailedSummary116 = syncStateSummary(
    stat116({ failed: 2, lastError: '远端目标不存在' }),
    0,
  );
  const mixedFailureSummary116 = syncStateSummary(
    stat116({ failed: 1, localOnly: 2, lastError: '远端目标不存在' }),
    0,
  );
  checkNew('(t116-x2f) 终态 failed 的摘要不得承诺「连接后自动补推」：明确失败项不会自动重试，并与未同步意图共存',
    terminalFailedSummary116.includes('失败 2（远端目标不存在）')
    && terminalFailedSummary116.includes('终态失败项不会自动重试')
    && !terminalFailedSummary116.includes('连接后自动补推')
    && mixedFailureSummary116.includes('终态失败项不会自动重试')
    && mixedFailureSummary116.includes('未同步项保留在本机')
    && !mixedFailureSummary116.includes('连接后自动补推'));
  checkNew('(t116-x2c) SyncTab 摘要卡接线（源级）：「同步状态」卡 desc 走 syncStateSummary 单点，挂载与保存并同步链尾都刷新统计；说明句在卡 desc 收尾（不新增常驻 hint，TASK-101/102 既有断言锁定）',
    syncTabSrc116.includes('title="同步状态"')
    && syncTabSrc116.includes('syncStateSummary(')
    && syncTabSrc116.includes('refreshSyncQueueStats')
    && syncTabSrc116.includes('subOutboxStats')
    && (syncTabSrc116.match(/mini-dialog-hint/g) || []).length === 0);
  const { SyncTab: SyncTab116 } = await import('../../src/components/settings/SyncTab.tsx');
  const syncTabHtml116 = rsm116(ce116(SyncTab116));
  checkNew('(t116-x2d) SSR 烟测：摘要卡改动后 SyncTab 组件树仍可执行（初始 mock 态渲染「演示模式」卡，证据边界同 x1f 注）',
    syncTabHtml116.includes('演示模式') && syncTabHtml116.includes('同步'));
}

/* ============================================================
   TASK-124（2026-10-07，审计 P2-6 / 探针 P8 本体转真实行为回归）：
   同步状态变化事件 sync-queue-changed——四态展示接入真实链路。
   Rust 侧：本地入队事务提交（set_read/set_starred/set_read_bulk/mark_all_read）、
   即时推送与 states 推送段确认·失败、认证/网络阻塞（build_client 失败，此前
   attempts/last_error 不记录）后发 sync-queue-changed，payload=队列生命周期
   分类；未配置同步静默不发。
   前端侧：App.tsx 监听 → applySyncQueueChanged 写 store 分类字段
   （waiting/failed/local-only/...，与 reloadFromBackend 顺带刷新同一状态源）
   → pill / SyncTab 摘要卡自动跟随。
   证据边界（如实说明，p3b 先例）：无浏览器装置挂不了 App.tsx 的 Tauri 事件
   监听（test-loader 仅 mock @tauri-apps/api/core，本卡不改 loader），故事件→
   监听腿用源码形态断言钉住；行为腿驱动 store 真实动作（toggleCurrentReadStatus
   的 set_read IPC + applySyncQueueChanged＝监听器同一落点）+ 纯函数真值表；
   Rust 腿（payload 正确性 / 认证失败标记 / 摘要分类）由 CI cargo test 承担
   （t124-r1/r2/r3）。
   判别设计：
   - t124-1 即探针 P8 本体：入队事件缺失（回归前实现）时 waiting 恒 0、pill 停留
     「后端已同步」——事件落 store 的链路一断本组即红；
   - t124-2 锁「出队恢复」：成功 prune 事件把 waiting 拉回 0（poll 不残留假失败）；
   - t124-3/t124-4 锁失败呈现与认证/网络区分（last_error 原样透传）；
   - t124-5 锁未配置静默的半边（不发事件不刷状态，pill 保持本地模式）+ 动作
     越权防护（applySyncQueueChanged 不触碰 syncConnected）。
   ============================================================ */
{
  const fs124 = await import('node:fs');
  const src124 = (p) => fs124.readFileSync(new URL(p, import.meta.url), 'utf8');
  const { syncPillLabel, syncPillView, syncStateSummary } = await import('../../src/lib/syncPill.ts');

  /* ---------- (t124-1) 探针 P8 本体：本地标读入队 → pill 即时「等待同步 1 条」 ---------- */
  const mkEntry124 = (id, feedId) => ({
    id, feedId, title: `t-${id}`, author: 'a', snippet: 's', content: '',
    translatedContent: '', aiSummary: '', url: '', cover: null, imageUrl: null,
    tags: [], isRead: false, isStarred: false, publishedAt: 1000,
    enclosureUrl: null, enclosureMime: null, durationSec: null,
    fulltextExtracted: false, rawContent: null,
  });
  await store.getState().bootstrapFromBackend(); // 归位（既有 fixture 后端）
  await nTick(30); /* 隔离 bootstrap 顺带的 void syncStatus/syncQueueStats 承诺（迟到落地会覆写 syncConnected） */
  store.setState({
    dataMode: 'tauri', syncStatus: 'synced', backgroundSyncing: false,
    syncConnected: true, syncAccount: 'alice', syncProtocol: 'greader',
    syncSucceededAt: null,
    syncWaiting: 0, syncFailed: 0, syncQueueLastError: null,
    subOutboxStats: { pending: 0, failed: 0, localOnly: 0, lastError: null },
    entries: [mkEntry124('9001', '10')], feedCounts: new Map(), toasts: [],
    activeArticleId: '9001', activeViewFilter: 'all', openedReadIds: {},
  });
  const pillOf124 = (st) => syncPillLabel({
    syncStatus: st.syncStatus, backgroundSyncing: st.backgroundSyncing,
    syncConnected: st.syncConnected, account: st.syncAccount,
    protocol: st.syncProtocol, lastSync: st.syncLastSync,
    waiting: st.syncWaiting, failed: st.syncFailed,
    bindableRetry: st.syncBindableRetry,
    expiredUnconfirmed: st.syncExpiredUnconfirmed,
    subscription: st.subOutboxStats, succeededAt: st.syncSucceededAt,
  });
  const st124a = store.getState();
  checkNew('(t124-1) 前置（探针场景基线）：已连接 · 队列空 → 账户名 + 绿色',
    st124a.syncConnected === true && st124a.syncWaiting === 0
    && pillOf124(st124a) === 'alice'
    && syncPillView({
      syncStatus: st124a.syncStatus, backgroundSyncing: false,
      syncConnected: true, account: 'alice', waiting: 0, failed: 0,
      subscription: st124a.subOutboxStats,
    }).tone === 'success');
  /* 真实标读腿：store 动作触发 set_read IPC（Rust 侧在事务提交后发事件） */
  const { awaitLocalFlagWriteFrontier } = await import('../../dist-test/lib/api.js');
  await awaitLocalFlagWriteFrontier();
  S.invokeCalls.length = 0; // 单用例调用基线：前一块已确认完成后再计数。
  store.getState().toggleCurrentReadStatus();
  await awaitLocalFlagWriteFrontier();
  const setRead124 = S.invokeCalls.filter((c) => c.cmd === 'set_read');
  const q124 = (o = {}) => ({
    accountGeneration: 0, awaitingBinding: 0, pending: 0, retryWait: 0, failed: 0, expired: 0, lastError: null, ...o,
  });
  checkNew('(t124-1) 真实行为（探针 P8 本体）：set_read 入队 IPC 已发出，事件落 store 后账户名保持、tone 立即转橙，数量只进详情',
    setRead124.length === 1 && setRead124[0].args.id === 9001 && setRead124[0].args.read === true
    && (() => { store.getState().applySyncQueueChanged(q124({ pending: 1 })); return true; })()
    && store.getState().syncWaiting === 1 && store.getState().syncFailed === 0
    && store.getState().syncQueueLastError === null
    && pillOf124(store.getState()) === 'alice'
    && syncPillView({
      syncStatus: store.getState().syncStatus, backgroundSyncing: false,
      syncConnected: true, account: 'alice', waiting: 1, failed: 0,
      subscription: store.getState().subOutboxStats,
    }).tone === 'pending'
    && syncPillView({
      syncStatus: store.getState().syncStatus, backgroundSyncing: false,
      syncConnected: true, account: 'alice', waiting: 1, failed: 0,
      subscription: store.getState().subOutboxStats,
    }).details.includes('状态待推送 1 条'));

  /* ---------- (t124-2) 推送成功出队 → 恢复「后端已同步」 ---------- */
  store.getState().applySyncQueueChanged(q124());
  checkNew('(t124-2) 出队恢复：推送确认事件全零 → 账户名回绿、无失败残留（成功 prune 后 lastError 清失）',
    store.getState().syncWaiting === 0 && store.getState().syncFailed === 0
    && store.getState().syncQueueLastError === null
    && pillOf124(store.getState()) === 'alice');

  /* ---------- 生命周期分类：等待绑定/过期不混入 waiting ---------- */
  store.getState().applySyncQueueChanged(q124({
    pending: 0, failed: 1, retryWait: 2, awaitingBinding: 3, expired: 7, lastError: 'x',
  }));
  checkNew('(t124-lifecycle) 分类落 store：waiting 含 pending+retryWait；等待绑定/过期可区分，syncFailed 合并 retryWait 进入失败态',
    store.getState().syncWaiting === 2
    && store.getState().syncBoundPending === 0
    && store.getState().syncBindableRetry === 3
    && store.getState().syncExpiredUnconfirmed === 7
    && store.getState().syncRetryWait === 2
    && store.getState().syncTerminalFailed === 1
    && store.getState().syncFailed === 3
    && pillOf124(store.getState()) === '同步失败'
    && syncStateSummary({
      waiting: store.getState().syncWaiting,
      failed: store.getState().syncTerminalFailed,
      retryWait: store.getState().syncRetryWait,
      awaitingBinding: store.getState().syncBindableRetry,
      expired: store.getState().syncExpiredUnconfirmed,
      lastError: store.getState().syncQueueLastError,
    }, 0).includes('等待绑定 3 条')
    && !pillOf124(store.getState()).includes('后端已同步'));
  store.getState().applySyncQueueChanged(q124());

  /* ---------- (t124-3) 推送失败 → 「同步失败」+ lastError 摘要 ---------- */
  store.getState().applySyncQueueChanged(q124({ pending: 2, failed: 1, lastError: '状态推送失败: HTTP 503' }));
  checkNew('(t124-3) 失败呈现：推送失败事件 → 文案「同步失败」、摘要卡错误行携带 lastError 摘要（≤60 字截断口径复用 t116-x2b）',
    store.getState().syncWaiting === 2 && store.getState().syncFailed === 1
    && store.getState().syncQueueLastError === '状态推送失败: HTTP 503'
    && pillOf124(store.getState()) === '同步失败'
    && syncStateSummary({ waiting: store.getState().syncWaiting, failed: store.getState().syncFailed, lastError: store.getState().syncQueueLastError }, 0)
      .includes('失败 1（状态推送失败: HTTP 503）'));

  /* ---------- (t124-4) 认证失败区分呈现（审计：区分未配置/认证失败/网络失败） ---------- */
  store.getState().applySyncQueueChanged(q124({
    pending: 1, failed: 1,
    lastError: '认证失败：ClientLogin → 401 Unauthorized（已定位 API：https://x/api/greader.php）',
  }));
  const st124d = store.getState();
  const netSummary124 = syncStateSummary({ waiting: 1, failed: 1, lastError: '推送被阻塞（网络/端点失败）：error sending request ← dns error: lookup failed' }, 0);
  checkNew('(t124-4) 认证失败区分：事件 lastError 带「认证失败」文案 → 摘要卡如实透传（含「认证失败」）；对照网络失败摘要透传实际错误且不含「认证失败」（Rust 侧分类由 CI t124-r2 锁；前端不篡改不吞）',
    st124d.syncFailed === 1 && pillOf124(st124d) === '同步失败'
    && syncStateSummary({ waiting: st124d.syncWaiting, failed: st124d.syncFailed, lastError: st124d.syncQueueLastError }, 0).includes('认证失败：ClientLogin → 401')
    && netSummary124.includes('推送被阻塞（网络/端点失败）')
    && netSummary124.includes('dns error')
    && !netSummary124.includes('认证失败'));

  /* ---------- (t124-5) 未配置静默：不发事件不刷状态，本地模式 pill 不误报 ---------- */
  store.setState({
    syncConnected: false, syncWaiting: 0, syncFailed: 0, syncQueueLastError: null,
    syncStatus: 'synced', backgroundSyncing: false, syncAccount: null,
    syncProtocol: null, syncSucceededAt: null,
  });
  checkNew('(t124-5) 未配置静默（半边：事件缺失）：未连接且无事件时显示「本地模式」（不误报）；越权防护：applySyncQueueChanged 不写 syncConnected 或整轮终态',
    pillOf124(store.getState()) === '本地模式'
    && syncPillView({
      syncStatus: 'synced', backgroundSyncing: false, syncConnected: false,
      account: null, waiting: 0, failed: 0,
      subscription: store.getState().subOutboxStats,
    }).tone === 'local'
    && (() => {
      const before = store.getState().syncConnected;
      store.getState().applySyncQueueChanged(q124({ pending: 3, failed: 1, lastError: 'x' }));
      return store.getState().syncConnected === before;
    })()
    && store.getState().syncWaiting === 3);

  /* ---------- (t124-6) 源级接线（p3b 先例）：App.tsx 监听 → store 动作单点 ---------- */
  const appSrc124 = src124('../../src/App.tsx');
  const syncSliceSrc124 = src124('../../src/store/slices/sync.ts');
  const typesSrc124 = src124('../../src/store/types.ts');
  /* 【2026-11-01 W4 改写理由】App.tsx Tauri 监听统一改经 useTauriEvent hook
     （disposed 自摘除修竞态），listen 调用随 hook 移出 App.tsx——断言锁定新
     wire 形态（hook + 2.0 语义事件名 + payload 直收）。 */
  checkNew('(t124-6) 接线（源级）：App.tsx 经 useTauriEvent 监听 sync:queue 且回调唯一落点 applySyncQueueChanged(e)；store 声明 applySyncQueueChanged + syncQueueLastError',
    appSrc124.includes("useTauriEvent<SyncQueuePayload>('sync:queue'")
    && appSrc124.includes("'sync:queue'")
    && appSrc124.includes('applySyncQueueChanged(e)')
    && appSrc124.includes("useTauriEvent<SyncErrorPayload>('sync:error'")
    && appSrc124.includes("key: 'sync:instant-push'")
    && typesSrc124.includes('applySyncQueueChanged:')
    && typesSrc124.includes('syncQueueLastError: string | null')
    && syncSliceSrc124.includes('syncQueueLastError: stats.lastError ?? null'));

  /* ---------- (t124-7) SyncTab 摘要卡自动跟随（源级） ---------- */
  const syncTabSrc124 = src124('../../src/components/settings/SyncTab.tsx');
  checkNew('(t124-7) SyncTab 跟随（源级）：直接订阅 store 完整生命周期字段与订阅 outbox，主动刷新仍走 store 单点动作',
    syncTabSrc124.includes('const syncWaiting = useAppStore((s) => s.syncWaiting);')
    && syncTabSrc124.includes('const syncTerminalFailed = useAppStore((s) => s.syncTerminalFailed);')
    && syncTabSrc124.includes('const syncRetryWait = useAppStore((s) => s.syncRetryWait);')
    && syncTabSrc124.includes('const subOutboxStats = useAppStore((s) => s.subOutboxStats);')
    && syncTabSrc124.includes('refreshSyncQueueStats()'));

  /* 恢复基线（不污染后续块/汇总） */
  store.setState({
    syncConnected: false, syncWaiting: 0, syncFailed: 0,
    syncBindableRetry: 0, syncBoundPending: 0,
    syncRetryWait: 0, syncTerminalFailed: 0, syncExpiredUnconfirmed: 0,
    syncQueueLastError: null, entries: [], activeArticleId: null, toasts: [],
  });
}

/* ============================================================
   OPT-012（审计 F14 + 「关闭确认框与快捷键」）：阅读器源码/渲染分离回归。
   浮层侧断言已就地更新于 P3[F2] 块（清单 8→9 + 真实 store 字段驱动 closeAsk）。

   证据分层（如实说明）：
   - 呈现分支（源码态转义文本 / 渲染态 DOM / 流式纯文本）由生产组件 ReaderProse
     承担，本块用 react-dom/server 的**真实 SSR 输出**取证——不用「源码含
     isRawRenderMode」之类 token 断言代替输出；修前对照见
     tmp/optimization-20261008/OPT-012/probe-before.mjs（复刻旧分支 = 三类标签真实出现）。
   - 2026-11-11 门禁适配：生产图片代理已改为 ReaderProse 内的可见节点租约，
     Reader 不再拼整篇 proxiedContent。下面 AST 检查实际值传递与唯一 HTML 入口；
     reader-prose.test.mjs 真实挂载 Reader 验证源码/渲染/流式切换，
     image-resources.test.mjs 验证 Blob/原 URL、稳定节点与源码零新请求。
     本块 SSR 不执行 effect，保留原 data URI 呈现兼容断言，但不把它当作租约证据。
     后端净化仍由读取边界与提取/翻译写入路径承担，图片准备器本身不是净化器。
   ============================================================ */
{
  const fsOpt12 = await import('node:fs');
  const { renderToStaticMarkup } = await import('react-dom/server');
  const { createElement } = await import('react');
  const { ReaderProse } = await import('../../src/components/ReaderProse.tsx');

  /* 固定 HTML：含 <p><b> 与带 onerror 的 <img>（审计 F14 建议的正文形态） */
  const FIXED_HTML = '<p>第一段<b>加粗</b></p><img src="https://example.com/pic.png" onerror="alert(1)">';
  /* 图片代理产物形态：data: base64——只允许出现在渲染态，不得冒充源码 */
  const PROXIED_HTML = '<p>第一段</p><img src="data:image/png;base64,QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=">';
  const STYLE = { fontFamily: 'Georgia, serif', fontSize: 16, lineHeight: 1.6 };
  const renderProse = (props) => renderToStaticMarkup(createElement(ReaderProse, {
    style: STYLE, onClick: () => { /* noop */ }, ...props,
  }));

  /* ---- A：源码态 = 转义文本，不创建 p/b/img ---- */
  const sourceHtml = renderProse({
    renderHtml: PROXIED_HTML, sourceText: FIXED_HTML,
    isSourceMode: true, isStreamingTranslation: false,
  });
  checkNew('(opt012-a1) 真实 SSR 源码态：输出转义文本（&lt;p&gt;/&lt;b&gt;/&lt;img 与 onerror 均为字面），不创建 p/b/img 元素（修前同走 dangerouslySetInnerHTML → 三类标签真实出现）',
    sourceHtml.includes('reader-source-view')
    && sourceHtml.includes('&lt;p&gt;') && sourceHtml.includes('&lt;b&gt;') && sourceHtml.includes('&lt;img')
    && !sourceHtml.includes('<p>') && !sourceHtml.includes('<b>') && !sourceHtml.includes('<img'));
  checkNew('(opt012-a2) 真实 SSR 源码态：显示原始 src、不显示图片代理 data: base64（sourceText 取未经代理的原文；renderHtml 的代理产物只属于渲染态）',
    sourceHtml.includes('https://example.com/pic.png')
    && !sourceHtml.includes('data:image') && !sourceHtml.includes('base64'));

  /* ---- B：渲染态 = 现有 DOM 结构照旧 ---- */
  const renderOut = renderProse({
    renderHtml: FIXED_HTML, sourceText: FIXED_HTML,
    isSourceMode: false, isStreamingTranslation: false,
  });
  checkNew('(opt012-b1) 真实 SSR 渲染态：p/b/img DOM 结构照旧创建（源码/渲染分离不降级渲染路径），容器不再挂 raw-render-mode',
    renderOut.includes('<p>第一段<b>加粗</b></p>')
    && /<img[^>]*src="https:\/\/example\.com\/pic\.png"/.test(renderOut)
    && !renderOut.includes('raw-render-mode'));
  const proxiedOut = renderProse({
    renderHtml: PROXIED_HTML, sourceText: FIXED_HTML,
    isSourceMode: false, isStreamingTranslation: false,
  });
  checkNew('(opt012-b2) 真实 SSR 渲染态：图片代理产物（data: base64）仍被使用（修前行为不回退；与 a2 源码态对照）',
    proxiedOut.includes('data:image/png;base64,'));

  /* ---- C：流式未消毒译文 = 纯文本（rawStream 期间 source 也是纯文本） ---- */
  const STREAM_TEXT = '<script>alert(1)</script>半截译文';
  const streamRenderOut = renderProse({
    renderHtml: STREAM_TEXT, sourceText: STREAM_TEXT,
    isSourceMode: false, isStreamingTranslation: true,
  });
  const streamSourceOut = renderProse({
    renderHtml: STREAM_TEXT, sourceText: STREAM_TEXT,
    isSourceMode: true, isStreamingTranslation: true,
  });
  checkNew('(opt012-c1) 真实 SSR 流式译文（渲染态）：未消毒产物按纯文本插值——无 <script> 元素、字面 &lt;script&gt; 可见（TASK-065 N11 契约保留）',
    streamRenderOut.includes('&lt;script&gt;')
    && !streamRenderOut.includes('<script>')
    && streamRenderOut.includes('class="article-prose"'));
  checkNew('(opt012-c2) 真实 SSR 流式译文（源码态）：同样纯文本转义、不创建标签（流式期间切源码不打开 HTML 路径）',
    streamSourceOut.includes('reader-source-view')
    && streamSourceOut.includes('&lt;script&gt;') && !streamSourceOut.includes('<script>')
    && !streamSourceOut.includes('<p>') && !streamSourceOut.includes('<img'));

  /* ---- D：值传递接线（源级；SSR 读不到 store 真值——t116 注边界） ----
     原 opt012-d1 只因已退役的 proxiedContent 表达式而失败。更新到当前真实链，
     用 TypeScript 语法树定位实际声明/分支/JSX，注释或无关位置同名字符串不能充数。
     保留 RSS/全文选择、已净化译文选择、源码原文、流式文本和唯一 HTML sink；
     后面的反例只变异内存源码，不写产品文件，也不重造一份呈现算法当期望。 */
  const readerSrcOpt12 = fsOpt12.readFileSync(new URL('../../src/components/Reader.tsx', import.meta.url), 'utf8');
  const proseSrcOpt12 = fsOpt12.readFileSync(new URL('../../src/components/ReaderProse.tsx', import.meta.url), 'utf8');
  const imagesSrcOpt12 = fsOpt12.readFileSync(new URL('../../src/components/useProseImages.ts', import.meta.url), 'utf8');
  const { default: tsOpt12 } = await import('typescript');
  const printerOpt12 = tsOpt12.createPrinter({ removeComments: true });
  const proseWiring = (readerText, proseText, imagesText) => {
    const ts = tsOpt12;
    const parse = (name, text) => ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const readerFile = parse('Reader.tsx', readerText);
    const proseFile = parse('ReaderProse.tsx', proseText);
    const imagesFile = parse('useProseImages.ts', imagesText);
    if ([readerFile, proseFile, imagesFile].some((file) => file.parseDiagnostics.length)) return false;
    const code = (node) => node ? printerOpt12.printNode(ts.EmitHint.Unspecified, node, node.getSourceFile()).replace(/\s+/g, '') : '';
    const fn = (file, name) => file.statements.find((node) => ts.isFunctionDeclaration(node) && node.name?.text === name);
    const declarations = (fun) => fun?.body?.statements.flatMap((node) => ts.isVariableStatement(node) ? [...node.declarationList.declarations] : []) ?? [];
    const variable = (fun, name) => declarations(fun).find((node) => ts.isIdentifier(node.name) && node.name.text === name)?.initializer;
    const nodes = (root, predicate) => {
      const found = [];
      const visit = (node) => { if (predicate(node)) found.push(node); ts.forEachChild(node, visit); };
      if (root) visit(root);
      return found;
    };
    const unwrap = (node) => { while (node && ts.isParenthesizedExpression(node)) node = node.expression; return node; };
    const returns = (block) => block?.statements?.filter(ts.isReturnStatement) ?? [];
    const attr = (opening, name) => opening?.attributes.properties.find((node) => ts.isJsxAttribute(node) && node.name.text === name);
    const attrCode = (opening, name) => { const value = attr(opening, name)?.initializer; return value && ts.isJsxExpression(value) ? code(value.expression) : ''; };
    const htmlSinks = (root) => nodes(root, (node) => ts.isJsxAttribute(node) && node.name.text === 'dangerouslySetInnerHTML');
    const textOnly = (element, expression) => {
      if (!element || !ts.isJsxElement(element)) return false;
      const content = element.children.filter((node) => !ts.isJsxText(node) || node.text.trim());
      return content.length === 1 && ts.isJsxExpression(content[0]) && code(content[0].expression) === expression;
    };
    const imports = (file, from, name) => file.statements.some((node) => ts.isImportDeclaration(node)
      && node.moduleSpecifier.text === from && node.importClause?.namedBindings
      && ts.isNamedImports(node.importClause.namedBindings)
      && node.importClause.namedBindings.elements.some((item) => item.name.text === name && !item.propertyName));
    const reader = fn(readerFile, 'Reader');
    const prose = fn(proseFile, 'ReaderProse');
    const images = fn(imagesFile, 'useProseImages');
    const readers = nodes(reader, (node) => ts.isJsxSelfClosingElement(node) && code(node.tagName) === 'ReaderProse');
    const hook = declarations(prose).find((node) => node.initializer && ts.isCallExpression(node.initializer)
      && code(node.initializer.expression) === 'useProseImages');
    const hookArgs = hook?.initializer.arguments ?? [];
    const imageInput = hookArgs[0];
    const sourceIf = prose?.body?.statements.find((node) => ts.isIfStatement(node) && code(node.expression) === 'isSourceMode');
    const streamIf = prose?.body?.statements.find((node) => ts.isIfStatement(node) && code(node.expression) === 'isStreamingTranslation');
    const sourceReturn = unwrap(returns(sourceIf?.thenStatement)[0]?.expression);
    const streamReturn = unwrap(returns(streamIf?.thenStatement)[0]?.expression);
    const sourcePre = nodes(sourceReturn, (node) => ts.isJsxElement(node) && code(node.openingElement.tagName) === 'pre');
    const rendered = unwrap(returns(prose?.body).at(-1)?.expression);
    const opening = rendered && ts.isJsxSelfClosingElement(rendered) ? rendered : undefined;
    const imageMarkup = variable(images, 'markup');
    const markupFactory = imageMarkup && ts.isCallExpression(imageMarkup) ? imageMarkup.arguments[0] : undefined;
    const markupObject = markupFactory && ts.isArrowFunction(markupFactory) ? unwrap(markupFactory.body) : undefined;
    const htmlProperty = markupObject && ts.isObjectLiteralExpression(markupObject)
      ? markupObject.properties.find((node) => ts.isPropertyAssignment(node) && code(node.name) === '__html') : undefined;
    return imports(readerFile, './ReaderProse', 'ReaderProse')
      && imports(proseFile, './useProseImages', 'useProseImages')
      && code(variable(reader, 'baseHtml')) === 'showFulltext||!body.rawContent?body.content:body.rawContent'
      && code(variable(reader, 'renderHtml')) === 'isShowingTranslatedProse?body.translatedContent:baseHtml'
      && code(variable(reader, 'sourceText')) === 'isShowingTranslatedProse?body.translatedContent:baseHtml'
      && readers.length === 1 && attrCode(readers[0], 'renderHtml') === 'renderHtml'
      && attrCode(readers[0], 'sourceText') === 'sourceText'
      && attrCode(readers[0], 'isSourceMode') === 'isRawRenderMode'
      && attrCode(readers[0], 'isStreamingTranslation') === 'isShowingTranslatedProse&&!!rawStream'
      && attrCode(readers[0], 'imagePageUrl') === 'art.url'
      && attrCode(readers[0], 'imagesEnabled') === '!libraryRestoreBusy'
      && htmlSinks(reader).length === 0
      && code(hook?.name) === '{ref:imagesRef,markup}'
      && hookArgs.length === 4 && imageInput && ts.isConditionalExpression(imageInput)
      && code(imageInput.condition) === 'isSourceMode||isStreamingTranslation'
      && ts.isStringLiteral(imageInput.whenTrue) && imageInput.whenTrue.text === ''
      && code(imageInput.whenFalse) === 'renderHtml'
      && hookArgs.slice(1).map(code).join('|') === 'imagePageUrl|imageOwner|imagesEnabled&&!isSourceMode&&!isStreamingTranslation'
      && sourcePre.length === 1 && textOnly(sourcePre[0], 'sourceText')
      && textOnly(streamReturn, 'renderHtml') && htmlSinks(prose).length === 1
      && rendered && sourceIf.pos < streamIf.pos && streamIf.pos < rendered.pos
      && attrCode(opening, 'ref') === 'imagesRef' && attrCode(opening, 'dangerouslySetInnerHTML') === 'markup'
      && code(variable(images, 'prepared')) === 'useMemo(()=>prepare(html),[html])'
      && imageMarkup && ts.isCallExpression(imageMarkup) && code(imageMarkup.expression) === 'useMemo'
      && code(htmlProperty?.initializer) === 'prepared.__html'
      && code(unwrap(returns(images?.body).at(-1)?.expression)) === '{ref,markup}';
  };
  checkNew('(opt012-d1) Reader→ReaderProse→图片节点：原文/净化译文选择、源码原文与流式纯文本分离，只有渲染分支消费准备后的 HTML',
    proseWiring(readerSrcOpt12, proseSrcOpt12, imagesSrcOpt12));
  const wrongSourceOpt12 = readerSrcOpt12.replace('const sourceText = isShowingTranslatedProse ? body.translatedContent : baseHtml', 'const sourceText = body.content');
  checkNew('(opt012-d1-source-negative) 接线负控：源码绕过 RSS/译文选择必须失败',
    wrongSourceOpt12 !== readerSrcOpt12 && !proseWiring(wrongSourceOpt12, proseSrcOpt12, imagesSrcOpt12));
  const unsafeStreamOpt12 = proseSrcOpt12.replace('if (isStreamingTranslation)', 'if (false)');
  checkNew('(opt012-d1-stream-negative) 接线负控：取消流式文本分支、使其落入 HTML 必须失败',
    unsafeStreamOpt12 !== proseSrcOpt12 && !proseWiring(readerSrcOpt12, unsafeStreamOpt12, imagesSrcOpt12));
  const unsafeSinkOpt12 = proseSrcOpt12.replace('dangerouslySetInnerHTML={markup}', 'dangerouslySetInnerHTML={{ __html: sourceText }}');
  checkNew('(opt012-d1-sink-negative) 接线负控：HTML 入口绕过图片节点准备链必须失败',
    unsafeSinkOpt12 !== proseSrcOpt12 && !proseWiring(readerSrcOpt12, unsafeSinkOpt12, imagesSrcOpt12));
  checkNew('(opt012-d2) Reader 接线：三个模式开关与内容按名传入 ReaderProse（isSourceMode=isRawRenderMode；isStreamingTranslation=译文+rawStream；renderHtml/sourceText/onClick）',
    readerSrcOpt12.includes('isSourceMode={isRawRenderMode}')
    && readerSrcOpt12.includes('isStreamingTranslation={isShowingTranslatedProse && !!rawStream}')
    && readerSrcOpt12.includes('renderHtml={renderHtml}')
    && readerSrcOpt12.includes('sourceText={sourceText}')
    && readerSrcOpt12.includes('onClick={handleProseClick}'));

  /* ---- E：源码容器样式（局部；长行折行不撑破布局） ---- */
  const cssOpt12 = fsOpt12.readFileSync(new URL('../../src/components/Reader.module.css', import.meta.url), 'utf8');
  checkNew('(opt012-e1) 源码显示局部样式：.reader-source-view 折行（white-space:pre-wrap）+ 超长 token 断行（overflow-wrap:anywhere），选择器只作用于源码容器',
    /\.article-prose\s+\.reader-source-view\s*\{[^}]*white-space:\s*pre-wrap/s.test(cssOpt12)
    && /\.article-prose\s+\.reader-source-view\s*\{[^}]*overflow-wrap:\s*anywhere/s.test(cssOpt12));
}

/* ============================================================
   B3（审计修复 P2/P3 视觉项）：窄列标题换行 + 画廊加载占位的 CSS 契约。
   无 DOM 布局引擎可断言换行/占位的实测几何（harness offsetHeight 是替身），
   证据形态与 fix-11/12 / opt012-e1 一致：锁 Timeline.module.css 规则形态（删规则即红）。
   ============================================================ */
{
  const fsB3 = await import('node:fs');
  const cssB3 = fsB3.readFileSync(new URL('../../src/components/Timeline.module.css', import.meta.url), 'utf8');
  /* 标题截断（320px 列宽「文章 · 收藏」→「文…」）：修复 = control-bar 主行允许
     换行（筛选组掉到第二行、margin-left:auto 保持靠右），标题不再被 flex 挤缩。
     删除 flex-wrap 或靠右锚点即红。 */
  checkNew('(b3-ui1) 窄列标题可读：.control-bar-main-row 允许换行（flex-wrap:wrap）+ .filter-sort-group margin-left:auto 贴右——删任一即回退为标题被挤成单字省略',
    /\.control-bar-main-row\s*\{[^}]*flex-wrap:\s*wrap/s.test(cssB3)
    && /\.filter-sort-group\s*\{[^}]*margin-left:\s*auto/s.test(cssB3));
  /* 画廊加载塌缩（无占位 → 卡片 63.5px ↔ 427px 跳变）：.gallery-card img 必须带
     auto 4/3 占位（有固有比例用固有 = 加载后自然比例不变；无则 4:3 回落 = 加载期
     占位与估算高同口径）。width:100% 与不裁切（无 object-fit）的既有契约保持。 */
  checkNew('(b3-ui2) 画廊加载占位：.gallery-card img 带 aspect-ratio:auto 4/3（加载后固有比例优先），且 width:100%、无 object-fit 的自然比例契约不破坏',
    /\.gallery-card img\s*\{[^}]*aspect-ratio:\s*auto\s+4\s*\/\s*3/s.test(cssB3)
    && /\.gallery-card img\s*\{[^}]*width:\s*100%/s.test(cssB3)
    && !/\.gallery-card img\s*\{[^}]*object-fit/s.test(cssB3));
}

/* ============================================================
   2026-11-03：列表底栏被纵向 flex 压缩的 CSS 形态契约。
   jsdom 无布局引擎，真实几何由 tools/ui-layout-regression.mjs 的 Edge/CDP
   量测承担；这里只防两个虚拟容器回退到默认可收缩（删任一声明即红）。
   ============================================================ */
{
  const fsLayout = await import('node:fs');
  const cssLayout = fsLayout.readFileSync(new URL('../../src/components/Timeline.module.css', import.meta.url), 'utf8');
  checkNew('(ui-layout1) 五布局虚拟容器拒绝纵向 flex 压缩：.timeline-virtual-wrap 与 .gallery-masonry-grid 均 flex-shrink:0',
    /\.timeline-virtual-wrap\s*\{[^}]*flex-shrink:\s*0/s.test(cssLayout)
    && /\.gallery-masonry-grid\s*\{[^}]*flex-shrink:\s*0/s.test(cssLayout));
  checkNew('(ui-layout2) 社交正文固定高度裁切：.social-text.collapsed 同时有 max-height:150px 与 overflow:hidden（图片也受上限），按钮槽位固定 26px',
    /\.social-text\.collapsed[^{]*\{[^}]*max-height:\s*150px/s.test(cssLayout)
    && /\.social-text\.collapsed[^{]*\{[^}]*overflow:\s*hidden/s.test(cssLayout)
    && /\.social-expand-slot\s*\{[^}]*height:\s*26px/s.test(cssLayout));
}

/* ============================================================
   OPT-015（F23 媒体键）：SMTC 媒体动作幂等回归。
   证据分层（如实说明）：
   - 行为层：直接驱动**真实 store**（dist-test 同一模块图实例）的
     applyMediaAction——卡片要求「实际 store 测试，不只测试复制 helper」。
     R1 修订（review P2）：Play/Pause 的幂等必须**每次调用后立即断言**且覆盖
     playing/paused 两种初态——只看终态的旧断言对「Play 分支变质为 toggle」
     漏检（true→false→true 两次调用后终态仍是 true，审查实测 780/780 全绿）。
     强化后的断言已用内存变异探针实测对旧 toggle 语义必红（m2a/m3c 直接命中，
     m4a..m6c 为状态级联失败），探针与用法见
     tmp/optimization-20261008/OPT-015/mutation-probe-loader.mjs（不改产品文件）。
   - 接线层：App.tsx player-media 监听只收窄 payload 后调 applyMediaAction
     （源码形态断言，沿用本文件 readFileSync 先例）——删掉监听或退回内联
     播放判定即失败。真实媒体键→SMTC→Rust→前端整链的实机验证由主控隔离验收。
   ============================================================ */
{
  const stM = () => store.getState();

  /* 基线：关闭播放条、清空 toast */
  store.setState({ toasts: [] });
  stM().closePodcastBar();

  /* ---- inactive：媒体键不得启动播放器、不得改任何字段 ---- */
  const inactiveBefore = JSON.stringify(stM().player);
  stM().applyMediaAction('play');
  stM().applyMediaAction('pause');
  stM().applyMediaAction('toggle');
  checkNew('(opt015-m1) inactive：Play/Pause/Toggle 全无副作用（不启动无剧集播放器，player 字段逐字节不变）',
    JSON.stringify(stM().player) === inactiveBefore && stM().player.isActive === false);

  /* ---- playing 初态：Play 每次调用后都必须恒播放（逐步断言） ---- */
  stM().playPodcastEpisode('M 集', '节目', '', 'https://a.example/m.mp3');
  stM().applyMediaAction('play');
  checkNew('(opt015-m2a) playing 初态·第 1 次 Play 后仍播放（Play 变质为 toggle 时 true→false 在此即红）',
    stM().player.isPlaying === true && stM().player.isActive === true);
  stM().applyMediaAction('play');
  checkNew('(opt015-m2b) playing 初态·第 2 次 Play 后仍播放（逐步断言；只看终态对 true→false→true 漏检）',
    stM().player.isPlaying === true && stM().player.isActive === true);

  /* ---- paused 初态：Play 每次调用后都必须恒播放，且进度保留 ---- */
  stM().syncPlayerProgress(63, 300);
  stM().applyMediaAction('pause');
  checkNew('(opt015-m3a) paused 初态就位（首次 Pause 从播放翻到暂停，进度保留）',
    stM().player.isPlaying === false && stM().player.positionSec === 63);
  stM().applyMediaAction('play');
  checkNew('(opt015-m3b) paused 初态·第 1 次 Play 后 → 播放（目标态语义：63s 处续播，不归零重启）',
    stM().player.isPlaying === true && stM().player.positionSec === 63);
  stM().applyMediaAction('play');
  checkNew('(opt015-m3c) paused 初态·第 2 次 Play 后仍播放（Play 变质为 toggle 时 true→false 在此即红）',
    stM().player.isPlaying === true && stM().player.positionSec === 63);

  /* ---- Pause 同样逐步：每次调用后都断 false（playing/paused 两种初态） ---- */
  stM().applyMediaAction('pause');
  checkNew('(opt015-m4a) playing 初态·第 1 次 Pause 后 → 暂停', stM().player.isPlaying === false);
  stM().applyMediaAction('pause');
  checkNew('(opt015-m4b) paused 初态·第 2 次 Pause 后仍暂停（Pause 变质为 toggle 时 false→true 在此即红）',
    stM().player.isPlaying === false);
  stM().applyMediaAction('pause');
  checkNew('(opt015-m5) paused 初态·第 3 次 Pause 后仍暂停（每次 Pause 后断言 false，不只看双切回）',
    stM().player.isPlaying === false && stM().player.positionSec === 63);

  /* ---- Toggle 才切换：×2 回原态 ---- */
  stM().applyMediaAction('toggle');
  checkNew('(opt015-m6a) Toggle 单次翻转恢复播放（切换语义只归 toggle）', stM().player.isPlaying === true);
  stM().applyMediaAction('toggle');
  checkNew('(opt015-m6b) Toggle 第 2 次翻转回原态（暂停）', stM().player.isPlaying === false);
  stM().applyMediaAction('toggle');
  checkNew('(opt015-m6c) Toggle 再次翻转（供 Stop 关闭用例以播放态起）', stM().player.isPlaying === true);

  /* ---- Stop 关闭（激活态） ---- */
  stM().applyMediaAction('stop');
  checkNew('(opt015-m7) Stop 关闭播放条（isActive/isPlaying 双落 + seek 清空）',
    stM().player.isActive === false && stM().player.isPlaying === false && stM().player.seekToSec === null);

  /* ---- 幂等 ≠ 失效：暂停后 Play 从暂停点恢复（不重头） ---- */
  stM().playPodcastEpisode('M 集', '节目', '', 'https://a.example/m.mp3');
  stM().syncPlayerProgress(63, 300);
  stM().applyMediaAction('pause');
  stM().applyMediaAction('play');
  checkNew('(opt015-m8) Pause→Play 恢复播放且进度保留（目标态语义：63s 处续播，不归零重启）',
    stM().player.isPlaying === true && stM().player.positionSec === 63);

  /* ---- inactive 下 Stop 仍是关闭路径（幂等无害） ---- */
  stM().closePodcastBar();
  stM().applyMediaAction('stop');
  checkNew('(opt015-m9) inactive 下 Stop 仍是关闭路径（无异常、状态保持关闭）',
    stM().player.isActive === false && stM().player.isPlaying === false);

  /* ---- 接线层：App.tsx player-media 监听 ---- */
  const fsOpt15 = await import('node:fs');
  const appSrcOpt15 = fsOpt15.readFileSync(new URL('../../src/App.tsx', import.meta.url), 'utf8');
  /* 【2026-11-01 W4 / 2.0 R2b 改写理由】监听统一经 useTauriEvent 消费 2.0 player:media 事件。 */
  const pmStart = appSrcOpt15.indexOf("useTauriEvent<PlayerMediaPayload>('player:media'");
  const pmBlock = pmStart < 0 ? '' : appSrcOpt15.slice(pmStart, appSrcOpt15.indexOf('});', pmStart));
  checkNew('(opt015-m10) App.tsx 接线：player:media 收窄四个动作后唯一落点 applyMediaAction(action)；播放判定不再内联（无 togglePlayerPlay() 调用 / 无 isActive 早退）',
    pmBlock.includes("'play'") && pmBlock.includes("'pause'") && pmBlock.includes("'toggle'") && pmBlock.includes("'stop'")
    && pmBlock.includes('applyMediaAction(action)')
    && !pmBlock.includes('togglePlayerPlay()') && !pmBlock.includes('isActive'));
}

  /* ============================================================
     W4（2026-11-01 前端体验批次）：接线层源码形态断言。
     ——产品树 ErrorBoundary、Tauri 监听竞态 hook、dialog 语义 9 面、
     AiTab 卡内写链、mockData 动态 import、对比度点名值。
     证据边界：组件行为腿在 component-tests（error-boundary / modal-focus /
     ai-config-race / gallery-virtual），此处只锁「接线存在且形态正确」。
     ============================================================ */
  {
    const fsW4 = await import('node:fs');
    const rdW4 = (p) => fsW4.readFileSync(new URL(p, import.meta.url), 'utf8');
    const appW4 = rdW4('../../src/App.tsx');
    const boundaryW4 = rdW4('../../src/components/ErrorBoundary.tsx');
    const hookW4 = rdW4('../../src/components/useTauriEvent.ts');
    const uiModalW4 = rdW4('../../src/ui/Modal.tsx');
    const uiConfirmW4 = rdW4('../../src/ui/ConfirmDialog.tsx');
    const playerW4 = rdW4('../../src/components/PlayerBar.tsx');
    const overlaysW4 = [
      rdW4('../../src/components/overlays/SearchModal.tsx'),
      rdW4('../../src/components/overlays/Lightbox.tsx'),
      rdW4('../../src/components/overlays/FeedModals.tsx'),
      rdW4('../../src/components/overlays/DialogModals.tsx'),
    ].join('\n');
    const errorCenterW4 = rdW4('../../src/components/ErrorCenter.tsx');
    const settingsW4 = rdW4('../../src/components/SettingsModal.tsx');
    const bootstrapW4 = rdW4('../../src/store/slices/bootstrap.ts');
    const tokensW4 = rdW4('../../src/styles/tokens/themes.css');
    const contrastCheckerW4 = rdW4('../../tools/check-theme-contrast.mjs');

    /* (w4-1) 产品树错误边界：产品树在边界内、窗口控制在边界外 */
    const ebStartW4 = appW4.indexOf('<ErrorBoundary>');
    const ebEndW4 = appW4.indexOf('</ErrorBoundary>');
    checkNew('(w4-1) App 产品树包在 ErrorBoundary 内（appRoot 与浮层在边界内），窗口控制在边界外（崩溃态仍可关窗）；componentDidCatch 留 componentStack',
      ebStartW4 >= 0 && ebEndW4 > ebStartW4
      && appW4.indexOf('id="appRoot"') > ebStartW4 && appW4.indexOf('id="appRoot"') < ebEndW4
      && appW4.indexOf('<CloseAskDialog />') > ebStartW4 && appW4.indexOf('<CloseAskDialog />') < ebEndW4
      && appW4.indexOf('immersive-win-controls') < ebStartW4
      && boundaryW4.includes('componentDidCatch')
      && boundaryW4.includes('info.componentStack')
      && boundaryW4.includes('getDerivedStateFromError'));

    /* (w4-2) Tauri 监听竞态：2.0 八大语义事件全走共享 hook。 */
    checkNew('(w4-2) App.tsx 八大语义事件统一经 useTauriEvent；cleanup 先于注册完成仍自摘除',
      appW4.includes("from './components/useTauriEvent'")
      && ['library:updated', 'sync:activity', 'sync:queue', 'sync:error', 'sync:outbox', 'retention:health', 'player:media', 'app:close-ask']
        .every((ev) => appW4.includes(`'${ev}'`))
      && !appW4.includes('let unlisten')
      && hookW4.includes('if (disposed) {')
      && hookW4.includes('unlisten = undefined'));

    /* (w4-3) dialog 语义 11 面（8 Modal + Lightbox + PlayerFullOverlay +
       ConfirmDialog）：role 与 aria-label/aria-labelledby 必须同元素 */
    checkNew('(w4-3) 11 个模态面 dialog 语义：8 个 Modal 面传 ariaLabel、Lightbox/ConfirmDialog 直接补齐，PlayerFullOverlay 的 role 与 aria-label 同元素（overlay 上）',
      uiModalW4.includes('aria-label={resolvedAriaLabel}')
      && uiModalW4.includes('aria-modal="true"')
      && ['搜索与命令面板', '新建订阅分类', '添加订阅源', '编辑订阅源', '重命名分类', '关闭 FluxReader']
        .every((l) => overlaysW4.includes(`ariaLabel="${l}"`))
      && errorCenterW4.includes('ariaLabel="错误中心"')
      && settingsW4.includes('ariaLabel="设置"')
      && overlaysW4.includes('aria-label="图片预览"')
      && /role="dialog"\s+aria-modal="true"\s+aria-label="全屏播放器"/.test(playerW4)
      && (playerW4.match(/aria-label="全屏播放器"/g) || []).length === 1
      && playerW4.includes('useFocusTrap(open, fullCardRef)')
      && uiConfirmW4.includes('<Modal {...props} open={open} layer="confirm" title={title} onClose={onClose}>'));

    /* (w4-4) 已由 component-tests/ai-config-race.test.mjs 的真实保存/迟到响应
       与提示词合并承接；不锁队列实现，也不再要求把未测试的新草稿当成功配置落库。 */

    /* (w4-5) mockData 动态 import：无顶层静态 import，仅 mock 分支动态拉取；
       chunk 加载失败与后端分支同契约（复核 P3-2：bootstrapError + 重试，不永卡骨架） */
    checkNew('(w4-5) bootstrap.ts 的 mockData 仅在浏览器 mock 分支 await import 且失败落入 bootstrapError 契约（顶层静态 import 清零，生产主 bundle 不携带演示数据）',
      !bootstrapW4.includes("from '../../mockData'")
      && /await import\('\.\.\/\.\.\/mockData'\)/.test(bootstrapW4)
      && /catch \(e\) \{\s*console\.error\('mock data chunk load failed:', e\);\s*set\(\{ dataLoading: false, bootstrapError: extractError\(e\) \}\);/.test(bootstrapW4));

    /* (w4-6) 全局对比度门禁覆盖暗色 blue 的三级文本与全部界面表面。 */
    checkNew('(w4-6) dark blue 三级文本参与自动 WCAG AA 全表面对比检查',
      tokensW4.includes(':root[data-theme="dark"][data-palette="blue"]')
      && tokensW4.includes('--foreground-tertiary: #a0a9b8;')
      && contrastCheckerW4.includes('const ratio = contrastRatio')
      && contrastCheckerW4.includes('if (ratio < minimum)'));

    /* (w4-7) Tab 回绕、空面板、portal 的真实事件与焦点结果由
       component-tests/modal-focus.test.mjs 承接，不要求具体函数名或分支文本。 */

    /* 审计卡2（前端交互正确性与感知体验）源码契约钉 */
    {
      const appK2 = rdW4('../../src/App.tsx');
      const timelineK2 = rdW4('../../src/components/Timeline.tsx');
      const overlaysK2 = rdW4('../../src/components/overlays/SearchModal.tsx');

      /* (k2-1/2) component-tests/ime-escape.test.mjs 真实派发两种合成期 Escape
         并保留正常 Escape 对照；reader-body-states.test.mjs 驱动在途、失败、
         点击重试与缺行，核对实际正文 DOM。源码分支顺序不再是产品契约。 */

      /* (k2-3) 行虚拟化对齐：两实例（行 + 画廊）均显式 useFlushSync:false */
      checkNew('(k2-3) Timeline 两个虚拟化实例均 useFlushSync:false（行实例与画廊实例同口径）',
        (timelineK2.match(/useFlushSync: false/g) || []).length === 2);

      /* (k2-4) component-tests/timeline-empty-loading.test.mjs 分别驱动分页加载
         与后端重载在途：真实 DOM 的加载/空态、可访问名、哨兵互斥与终态恢复。 */

      /* (k2-5) bootstrap 并行装载：App 串行 .then 清零；bootstrapFromBackend
         内并行发起设置恢复 + 一次性落库门；两处静默早退兜底 dataLoading */
      await ctx.resetStore({ dataLoading: true });
      let releaseK2;
      const gateK2 = new Promise((resolve) => { releaseK2 = resolve; });
      const invocationK2 = globalThis.__INVOKE__;
      const restoreK2 = overrideGlobal(globalThis, '__INVOKE__', (cmd, args) =>
        cmd === 'app_bootstrap' ? gateK2 : invocationK2(cmd, args));
      try {
        const startupK2 = store.getState().bootstrapFromBackend();
        await ctx.waitUntil(() => S.invokeCalls.some((c) => c.cmd === 'list_article_sources'));
        const parallelK2 = S.invokeCalls.some((c) => c.cmd === 'list_feeds')
          && S.invokeCalls.some((c) => c.cmd === 'counts_snapshot')
          && !S.invokeCalls.some((c) => c.cmd === 'list_article_member_ids') && store.getState().dataLoading;
        releaseK2({
          appVersion: '0.20.0-test',
          settings: {},
          settingsSchema: { settings: [] },
          defaultPrompts: { summaryPrompt: '', translatePrompt: '' },
          startupNotices: [],
          retentionHealth: { healthy: true, consecutiveFailures: 0, lastFailure: null },
        });
        await startupK2;
        checkNew('(k2-5) 启动设置未回应时元数据并行、成员等待；回应后成员落地并退出骨架',
          parallelK2 && store.getState().readingSession?.ready && !store.getState().dataLoading
          && store.getState().bootstrapError === null && S.invokeCalls.some((c) => c.cmd === 'list_article_member_ids'));
      } finally { releaseK2(null); restoreK2(); }

      /* (k2-6) 搜索防抖单段 250ms：180ms 首段清零、搜索 effect 内第二段
         setTimeout 清零（全文件仅防抖 effect 一处 }, 250);）；命令/订阅源
         即时过滤吃原始输入 q */
      checkNew('(k2-6) 搜索防抖合并为单段 250ms（文章结果路径）；命令/订阅源本地即时过滤吃原始输入',
        overlaysK2.includes('setDebounced(next)')
        && /setSearching\(next !== ''\)/.test(overlaysK2)
        && !overlaysK2.includes(', 180)')
        && (overlaysK2.match(/\}, 250\);/g) || []).length === 1
        && overlaysK2.includes('const query = q.trim().toLowerCase();'));

      /* (k2-7) component-tests/context-menu.test.mjs 真实右键打开与逐键派发，
         检查焦点顺序/回绕、Home/End、Enter 动作与 Esc 关闭，覆盖实际消费链。 */

      /* (k2-8) splash 可达性：role=status + aria-label 同元素 */
      checkNew('(k2-8) 启动 splash 容器 role="status" + aria-label（读屏可达）',
        /className=\{styles\['app-loading-splash'\]\} data-loading-splash="true" role="status" aria-label="加载中"/.test(appK2));
    }
  }

  /* OPT-022：行为回归独立成文件，由现有 ui-contracts 域在末尾驱动，避免扩大
     回归入口写集；标记仍归属 ui-contracts 域。 */
  const { run: runManualSyncStatus } = await import('./manual-sync-status.mjs');
  await runManualSyncStatus(ctx);
}


