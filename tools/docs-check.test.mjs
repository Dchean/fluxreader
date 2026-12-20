import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { checkDocs } from './docs-check.mjs';

const tick = String.fromCharCode(96);
const fence = tick.repeat(3);
const stateHeadings = [
  '当前阶段与活跃规格',
  '当前切片开工快照',
  '切片进度与依赖',
  '验证证据与停点',
];

const validState = (extra = '') => [
  '> 写入契约：仅记录当前事实与停点。',
  ...stateHeadings.map((heading) => '## ' + heading + '\n当前状态。'),
  extra,
].filter(Boolean).join('\n');

const validDecisions = [
  '## 一、永久产品与交互红线',
  '稳定体验决定。',
  '## 二、当前架构与技术契约',
  '模块边界与数据兼容基线。',
].join('\n');

const validMap = [
  '## 进程与依赖方向',
  '应用由前端经 IPC 调用后端。',
  '## 统一收口点',
  '共享入口集中登记。',
  '## 前端 src/',
  '前端模块。',
  '## 后端 src-tauri/src/',
  '后端模块。',
  '## 外部协议与发布参考',
  '- [同步矩阵](../docs/sync-compat-matrix.md)',
  '- [便携备份](../docs/backup.md)',
  '- [发布流程](../docs/release.md)',
].join('\n');

const lessonEntry = (number, fields = ['规则', '错因', 'Done right']) => [
  '## ' + number + '. 样例教训 — Seen 1× 2026-12-18',
  ...fields.map((field) => '- **' + field + '**：说明。'),
].join('\n');

const createFixture = (context) => {
  const tempRoot = mkdtempSync(join(tmpdir(), 'fluxreader-docs-check-'));
  const rootDir = join(tempRoot, 'repo');
  mkdirSync(rootDir, { recursive: true });
  context.after(() => rmSync(tempRoot, { recursive: true, force: true }));

  const put = (relativePath, content = '') => {
    const fullPath = join(rootDir, relativePath);
    mkdirSync(dirname(fullPath), { recursive: true });
    writeFileSync(fullPath, content, 'utf8');
  };

  put('AGENTS.md', '# Project rules\n');
  put('CLAUDE.md', '@AGENTS.md\n');
  put('README.md', '# Project\n');
  put('docs/sync-compat-matrix.md', '# Sync matrix\n');
  put('docs/backup.md', '# Backup\n\n## 格式\n说明。\n');
  put('docs/release.md', '# Release\n');
  put('.agents/state.md', validState());
  put('.agents/map.md', validMap);
  put('.agents/decisions.md', validDecisions);
  put('.agents/LESSONS.md', '# Lessons\n\n' + lessonEntry(1));
  put('.agents/specs/current-spec.md', '# Active spec\n\n[备份](../../docs/backup.md#格式)\n');
  return { rootDir, put };
};

const allFailures = (rootDir) => checkDocs({ rootDir }).failures.join('\n');

test('accepts a valid minimal single-track repository fixture', (context) => {
  const { rootDir } = createFixture(context);
  const result = checkDocs({ rootDir });
  assert.equal(result.ok, true, result.failures.join('\n'));
  assert.equal(result.failures.length, 0);
  assert.equal(result.checkedDocsCount, 3);
});

test('rejects an unapproved root Markdown file', (context) => {
  const { rootDir, put } = createFixture(context);
  put('notes.md', '# Extra\n');
  assert.match(allFailures(rootDir), /根目录 Markdown 不在白名单/);
});

test('rejects an unapproved active agents Markdown file', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/extra.md', '# Extra\n');
  assert.match(allFailures(rootDir), /活跃台账 Markdown 不在白名单/);
});

test('requires the permanent current spec file', (context) => {
  const { rootDir } = createFixture(context);
  rmSync(join(rootDir, '.agents/specs/current-spec.md'));
  assert.match(allFailures(rootDir), /\.agents\/specs\/current-spec\.md: 必需文件缺失/);
});

test('rejects unapproved docs Markdown outside the 3-file whitelist', (context) => {
  const { rootDir, put } = createFixture(context);
  put('docs/guides/nested.md', '# Nested\n');
  assert.match(allFailures(rootDir), /docs\/ Markdown 不在单轨静态参考白名单/);
});

test('requires every whitelisted docs file to be registered in map.md', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/map.md', validMap.replace('- [发布流程](../docs/release.md)\n', '').replace('- [发布流程](../docs/release.md)', ''));
  assert.match(allFailures(rootDir), /docs\/ 静态参考未在模块地图唯一登记：release\.md/);
});

test('rejects archive files without extensions', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/archive/specs/snapshot', 'archived');
  assert.match(allFailures(rootDir), /归档文件必须有扩展名/);
});

test('rejects state files above sixty lines', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/state.md', validState(Array.from({ length: 60 }, () => 'detail').join('\n')));
  assert.match(allFailures(rootDir), /总行数 .* 超过 60 行/);
});

for (const [label, stateText] of [
  ['an added heading', validState() + '\n## 私加标题\n内容。'],
  ['a missing heading', validState().replace('## 当前切片开工快照\n当前状态。\n', '')],
  ['a renamed heading', validState().replace('## 验证证据与停点', '## 下一步')],
]) {
  test('rejects state schema with ' + label, (context) => {
    const { rootDir, put } = createFixture(context);
    put('.agents/state.md', stateText);
    assert.match(allFailures(rootDir), /二级标题必须依序为/);
  });
}

test('ignores fenced state headings when validating the schema', (context) => {
  const { rootDir, put } = createFixture(context);
  const fakeHeadings = stateHeadings.map((heading) => '## ' + heading).join('\n');
  put('.agents/state.md', '> 写入契约。\n' + fence + 'md\n' + fakeHeadings + '\n' + fence + '\n');
  assert.match(allFailures(rootDir), /二级标题必须依序为/);
});

for (const [label, decisionsText] of [
  ['an old A-D layout', '## A. 产品\nx\n## B. 数据\nx\n## C. 架构\nx\n## D. 流程\nx\n'],
  ['a missing category', '## 一、永久产品与交互红线\nx\n'],
  ['a renamed category', validDecisions.replace('## 二、当前架构与技术契约', '## 二、其他')],
]) {
  test('rejects decisions schema with ' + label, (context) => {
    const { rootDir, put } = createFixture(context);
    put('.agents/decisions.md', decisionsText);
    assert.match(allFailures(rootDir), /二级标题必须恰为严格二分/);
  });
}

test('ignores fenced decisions headings when validating the schema', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/decisions.md', '# Decisions\n' + fence + 'md\n' + validDecisions + '\n' + fence + '\n');
  assert.match(allFailures(rootDir), /二级标题必须恰为严格二分/);
});

test('rejects a map missing a required section', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/map.md', validMap.replace('## 统一收口点\n共享入口集中登记。\n', ''));
  assert.match(allFailures(rootDir), /缺少必需章节：统一收口点/);
});

test('rejects duplicate map headings', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/map.md', validMap + '\n## 前端 src/\n重复标题。\n');
  assert.match(allFailures(rootDir), /二级标题重复：前端 src\//);
});

test('ignores fenced map headings when validating required sections', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/map.md', '# Map\n' + fence + 'md\n' + validMap + '\n' + fence + '\n');
  assert.match(allFailures(rootDir), /缺少必需章节：进程与依赖方向/);
});

test('accepts an empty lessons ledger after all lessons retire', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/LESSONS.md', '# Lessons\n');
  const result = checkDocs({ rootDir });
  assert.equal(result.ok, true, result.failures.join('\n'));
});

test('rejects a lessons ledger with thirteen entries', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/LESSONS.md', Array.from({ length: 13 }, (_, index) => lessonEntry(index + 1)).join('\n\n'));
  assert.match(allFailures(rootDir), /教训条目数须在 0\.\.=12，实际 13/);
});

test('rejects a lesson title without a date', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/LESSONS.md', '# Lessons\n\n## 1. Missing date — Seen 1×\n- **规则**：x\n- **错因**：x\n- **Done right**：x\n');
  assert.match(allFailures(rootDir), /条目标题格式或序号无效/);
});

test('ignores fenced lessons fields when validating entry bodies', (context) => {
  const { rootDir, put } = createFixture(context);
  const fields = ['- **规则**：规则。', '- **错因**：错因。', '- **Done right**：防线。'].join('\n');
  put('.agents/LESSONS.md', '# Lessons\n\n## 1. 样例 — Seen 1× 2026-12-18\n' + fence + 'md\n' + fields + '\n' + fence + '\n');
  assert.match(allFailures(rootDir), /缺少字段 - \*\*规则\*\*/);
});

for (const missingField of ['规则', '错因', 'Done right']) {
  test('rejects a lesson missing ' + missingField, (context) => {
    const { rootDir, put } = createFixture(context);
    const fields = ['规则', '错因', 'Done right'].filter((field) => field !== missingField);
    put('.agents/LESSONS.md', '# Lessons\n\n' + lessonEntry(1, fields));
    assert.match(allFailures(rootDir), /缺少字段/);
  });
}

test('rejects path-and-line references in active agents ledgers', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/state.md', validState() + '\n引用 ' + tick + 'src/file.ts:123' + tick + '。\n');
  assert.match(allFailures(rootDir), /不得写行号引用：src\/file\.ts:123/);
});

test('rejects a dead source path', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', '不存在 ' + tick + 'src/missing.ts' + tick + '。\n');
  assert.match(allFailures(rootDir), /路径不存在：src\/missing\.ts/);
});

test('rejects source paths escaping the repository root', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', '越界 ' + tick + 'src/../../outside.txt' + tick + '。\n');
  assert.match(allFailures(rootDir), /路径越界|解析后越界/);
});

test('normalizes a leading dot segment before checking source paths', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', tick + './src/missing.ts' + tick + '\n');
  assert.match(allFailures(rootDir), /路径不存在：src\/missing\.ts/);
});

test('rejects parent-relative source paths before prefix matching', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', tick + '../outside.ts' + tick + '\n');
  assert.match(allFailures(rootDir), /路径越界：\.\.\/outside\.ts/);
});

test('normalizes Windows separators before checking source paths', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', tick + 'src\\missing.ts' + tick + '\n');
  assert.match(allFailures(rootDir), /路径不存在：src\/missing\.ts/);
});

for (const marker of ['[目标]', '[历史·旧版]', '[忽略项]']) {
  test('a ' + marker + ' marker exempts only its adjacent path token', (context) => {
    const { rootDir, put } = createFixture(context);
    put('AGENTS.md', marker + ' ' + tick + 'src/generated.ts' + tick + '，同时 ' + tick + 'src/missing.ts' + tick + '。\n');
    const failures = allFailures(rootDir);
    assert.doesNotMatch(failures, /src\/generated\.ts/);
    assert.match(failures, /src\/missing\.ts/);
  });
}

test('checks Markdown links inside active agents ledgers', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/map.md', validMap + '\n[Missing](../docs/missing.md)\n');
  assert.match(allFailures(rootDir), /\.agents\/map\.md: 链接目标不存在：\.\.\/docs\/missing\.md/);
});

test('rejects a Markdown link with a missing anchor', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/specs/current-spec.md', '# Spec\n\n[备份](../../docs/backup.md#missing-anchor)\n');
  assert.match(allFailures(rootDir), /锚点不存在：\.\.\/\.\.\/docs\/backup\.md#missing-anchor/);
});

test('rejects reverse links from active docs into .agents/archive/', (context) => {
  const { rootDir, put } = createFixture(context);
  put('.agents/archive/old.md', '# Old\n');
  put('docs/backup.md', '# Backup\n\n[历史](../.agents/archive/old.md)\n');
  assert.match(allFailures(rootDir), /活跃文档禁止反向链接归档区/);
});

for (const drivePath of ['C:\\Users\\demo\\repo', 'D:/soft/demo']) {
  test('rejects Windows machine drive path ' + drivePath, (context) => {
    const { rootDir, put } = createFixture(context);
    put('AGENTS.md', '# Rules\n路径：' + drivePath + '\n');
    assert.match(allFailures(rootDir), /不得包含本机绝对路径盘符/);
  });
}

test('does not false-positive URLs as drive paths', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', '# Rules\n参考 https://example.com/a/b 与 file:///tmp\n');
  const result = checkDocs({ rootDir });
  assert.equal(result.ok, true, result.failures.join('\n'));
});

test('accepts symbols, anchors, brace expansions, and wildcard parent directories', (context) => {
  const { rootDir, put } = createFixture(context);
  put('src-tauri/src/storage/path.rs', '');
  put('src/a.rs', '');
  put('src/b.rs', '');
  put('src/dir/item.rs', '');
  put('AGENTS.md', [
    tick + 'src-tauri/src/storage/path.rs::degradation_reason(...)' + tick,
    tick + 'docs/backup.md#格式' + tick,
    tick + 'src/{a,b}.rs' + tick,
    tick + 'src/dir/*.rs' + tick,
    '\x60\x60\x60text',
    tick + 'src/fenced-missing.rs' + tick,
    '\x60\x60\x60',
  ].join('\n'));
  const result = checkDocs({ rootDir });
  assert.equal(result.ok, true, result.failures.join('\n'));
});

test('checks the static parent of wildcard paths', (context) => {
  const { rootDir, put } = createFixture(context);
  put('AGENTS.md', tick + 'src/missing/*.rs' + tick + '\n');
  assert.match(allFailures(rootDir), /通配符静态父目录不存在：src\/missing/);
});

test('rejects wildcard paths whose static parent is a file', (context) => {
  const { rootDir, put } = createFixture(context);
  put('src/store.ts', '');
  put('AGENTS.md', tick + 'src/store.ts/*.rs' + tick + '\n');
  assert.match(allFailures(rootDir), /通配符静态父路径不是目录：src\/store\.ts/);
});

for (const lineReference of ['src/store.ts#L12', 'src/store.ts#L12-L15']) {
  test('rejects GitHub line anchor ' + lineReference, (context) => {
    const { rootDir, put } = createFixture(context);
    put('src/store.ts', '');
    put('.agents/state.md', validState() + '\n引用 ' + tick + lineReference + tick + '。\n');
    const failures = allFailures(rootDir);
    assert.ok(failures.includes('不得写行号引用：' + lineReference), failures);
  });
}
