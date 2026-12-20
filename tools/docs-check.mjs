import { existsSync, readFileSync, readdirSync, realpathSync, statSync } from 'node:fs';
import { dirname, extname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const REQUIRED_FILES = [
  'AGENTS.md',
  'CLAUDE.md',
  'README.md',
  '.agents/state.md',
  '.agents/map.md',
  '.agents/decisions.md',
  '.agents/LESSONS.md',
  '.agents/specs/current-spec.md',
];
const ROOT_MARKDOWN = new Set(['README.md', 'AGENTS.md', 'CLAUDE.md']);
const ALLOWED_DOCS_MARKDOWN = new Set([
  'sync-compat-matrix.md',
  'backup.md',
  'release.md',
]);
const ACTIVE_AGENT_MARKDOWN = new Set([
  'state.md',
  'map.md',
  'decisions.md',
  'LESSONS.md',
  'specs/current-spec.md',
]);
const STATE_HEADINGS = ['当前阶段与活跃规格', '当前切片开工快照', '切片进度与依赖', '验证证据与停点'];
const DECISION_PREFIXES = [/^一、永久产品与交互红线$/, /^二、当前架构与技术契约$/];
const MAP_SECTIONS = [
  ['进程与依赖方向', (heading) => heading.includes('进程与依赖方向')],
  ['统一收口点', (heading) => heading.includes('统一收口点')],
  ['前端 src/', (heading) => heading.startsWith('前端') && heading.includes('src/')],
  ['后端 src-tauri/src/', (heading) => heading.startsWith('后端') && heading.includes('src-tauri/src/')],
  ['外部协议与发布参考', (heading) => heading.includes('外部协议与发布参考')],
];
const MACHINE_DRIVE_PATH = /(?<![A-Za-z0-9+.-])[A-Za-z]:[\\/]/g;
const LEDGER_LINE_FILES = new Set([
  '.agents/state.md',
  '.agents/map.md',
  '.agents/decisions.md',
  '.agents/LESSONS.md',
]);
const LINE_REF = /\b[\w./-]+\.(?:rs|ts|tsx|js|mjs|css|sql|json|md|yml|yaml)(?::\d+\b|#L\d+(?:-L\d+)?\b)/g;
const PATH_PREFIX = /^(?:src|src-tauri|tools|docs|\.agents|\.github)\//;
const SCHEME = /^[a-z][a-z0-9+.-]*:/i;
const FENCE = /^\s*(?:\x60{3}|~{3})/;

const walkFiles = (directory) => {
  if (!existsSync(directory)) return [];
  const entries = readdirSync(directory, { withFileTypes: true });
  const result = [];
  for (const entry of entries) {
    const fullPath = join(directory, entry.name);
    if (entry.isDirectory()) result.push(...walkFiles(fullPath));
    else if (entry.isFile() || entry.isSymbolicLink()) result.push(fullPath);
  }
  return result;
};

const markdownFiles = (files) => files.filter((file) => extname(file).toLowerCase() === '.md');

const relativePath = (rootDir, file) => relative(rootDir, file).split(sep).join('/');

const stripFences = (text) => {
  const lines = [];
  let fenced = false;
  for (const line of text.split(/\r?\n/)) {
    if (FENCE.test(line)) {
      fenced = !fenced;
      continue;
    }
    if (!fenced) lines.push(line);
  }
  return lines.join('\n');
};

const headings = (text) => [...text.matchAll(/^##\s+(.+?)\s*$/gm)].map((match) => match[1].trim());

const linkTargets = (text) => {
  const targets = [];
  let index = 0;
  while ((index = text.indexOf('](', index)) !== -1) {
    const start = index + 2;
    const end = text.indexOf(')', start);
    if (end === -1) break;
    let target = text.slice(start, end).trim().split(/\s+/)[0];
    if (target.startsWith('<') && target.endsWith('>')) target = target.slice(1, -1);
    if (target) targets.push(target);
    index = end + 1;
  }
  return targets;
};

const slug = (heading) => heading
  .trim()
  .toLowerCase()
  .replace(/[^\p{L}\p{N}\s_-]/gu, '')
  .replace(/\s+/g, '-');

const anchorsOf = (text) => {
  const anchors = new Set();
  for (const match of text.matchAll(/<a\s+id="([^"]+)"/g)) anchors.add(match[1].toLowerCase());
  for (const match of text.matchAll(/^#{1,6}\s+(.+)$/gm)) anchors.add(slug(match[1]));
  return anchors;
};

const isInsideRoot = (rootDir, candidate) => {
  const pathFromRoot = relative(rootDir, candidate);
  return pathFromRoot === '' || (
    pathFromRoot !== '..' &&
    !pathFromRoot.startsWith('..' + sep) &&
    !isAbsolute(pathFromRoot)
  );
};

const normalizePathToken = (token) => {
  let candidate = token.replaceAll('\\', '/');
  while (candidate.startsWith('./')) candidate = candidate.slice(2);
  return candidate;
};

const braceVariants = (value) => {
  const match = value.match(/\{([^{}]+)\}/);
  if (!match || !match[1].includes(',')) return [value];
  const prefix = value.slice(0, match.index);
  const suffix = value.slice(match.index + match[0].length);
  return match[1].split(',').map((part) => prefix + part + suffix);
};

const sourcePath = (token) => {
  let candidate = token.split('#', 1)[0];
  const symbol = candidate.match(/::[A-Za-z0-9_]+(?:\([^)]*\))?/);
  if (symbol) candidate = candidate.slice(0, symbol.index);
  return candidate.replaceAll('\\', '/');
};

const markerBeforeToken = (text, tokenIndex) => {
  const before = text.slice(0, tokenIndex);
  return /\[(?:目标|历史|忽略项)(?:·[^\]]+)?\][ \t]{0,3}$/.test(before);
};

const resolveSourceToken = (rootDir, token) => {
  const normalizedToken = normalizePathToken(token);
  if (normalizedToken.startsWith('../')) return ['路径越界：' + normalizedToken];
  const candidatePaths = braceVariants(sourcePath(normalizedToken));
  const failures = [];
  for (const candidatePath of candidatePaths) {
    const parts = candidatePath.split('/');
    const wildcardIndex = parts.findIndex((part) => part.includes('*'));
    const staticPath = wildcardIndex === -1 ? candidatePath : parts.slice(0, wildcardIndex).join('/');
    const absolutePath = resolve(rootDir, staticPath);
    if (!isInsideRoot(rootDir, absolutePath)) {
      failures.push('路径越界：' + candidatePath);
      continue;
    }
    if (!existsSync(absolutePath)) {
      failures.push((wildcardIndex === -1 ? '路径不存在' : '通配符静态父目录不存在') + '：' + staticPath);
      continue;
    }
    if (wildcardIndex !== -1) {
      let parentIsDirectory = false;
      try {
        parentIsDirectory = statSync(absolutePath).isDirectory();
      } catch {
        parentIsDirectory = false;
      }
      if (!parentIsDirectory) {
        failures.push('通配符静态父路径不是目录：' + staticPath);
        continue;
      }
    }
    const realPath = realpathSync(absolutePath);
    if (!isInsideRoot(rootDir, realPath)) failures.push('解析后越界：' + staticPath);
  }
  return failures;
};

const isExternal = (target) => SCHEME.test(target) || target.startsWith('//');

const checkMarkdownLinks = (rootDir, markdownPaths, fail) => {
  for (const markdownPath of markdownPaths) {
    const text = stripFences(readFileSync(markdownPath, 'utf8'));
    for (const target of linkTargets(text)) {
      if (isExternal(target)) continue;
      const hashIndex = target.indexOf('#');
      let pathPart;
      let fragment;
      try {
        pathPart = decodeURIComponent(hashIndex === -1 ? target : target.slice(0, hashIndex));
        fragment = hashIndex === -1 ? '' : decodeURIComponent(target.slice(hashIndex + 1));
      } catch {
        fail(relativePath(rootDir, markdownPath), '链接含无效百分号编码：' + target);
        continue;
      }
      const absoluteTarget = pathPart ? resolve(dirname(markdownPath), pathPart) : markdownPath;
      if (!isInsideRoot(rootDir, absoluteTarget)) {
        fail(relativePath(rootDir, markdownPath), '链接越界：' + target);
        continue;
      }
      if (!existsSync(absoluteTarget)) {
        fail(relativePath(rootDir, markdownPath), '链接目标不存在：' + target);
        continue;
      }
      const targetRel = relativePath(rootDir, absoluteTarget);
      if (targetRel === '.agents/archive' || targetRel.startsWith('.agents/archive/')) {
        fail(relativePath(rootDir, markdownPath), '活跃文档禁止反向链接归档区：' + target);
        continue;
      }
      if (!fragment || extname(absoluteTarget).toLowerCase() !== '.md') continue;
      if (!anchorsOf(readFileSync(absoluteTarget, 'utf8')).has(fragment.toLowerCase())) {
        fail(relativePath(rootDir, markdownPath), '锚点不存在：' + target);
      }
    }
  }
};

export function checkDocs({ rootDir = DEFAULT_ROOT } = {}) {
  const resolvedRoot = resolve(rootDir);
  const failures = [];
  const fail = (file, message) => failures.push(file + ': ' + message);
  const readText = (relativeFile) => {
    const fullPath = join(resolvedRoot, relativeFile);
    return existsSync(fullPath) ? readFileSync(fullPath, 'utf8') : '';
  };

  for (const requiredFile of REQUIRED_FILES) {
    if (!existsSync(join(resolvedRoot, requiredFile))) fail(requiredFile, '必需文件缺失');
  }

  const rootFiles = readdirSync(resolvedRoot, { withFileTypes: true });
  for (const entry of rootFiles) {
    if (entry.isFile() && extname(entry.name).toLowerCase() === '.md' && !ROOT_MARKDOWN.has(entry.name)) {
      fail(entry.name, '根目录 Markdown 不在白名单');
    }
  }

  const agentsDir = join(resolvedRoot, '.agents');
  const agentsFiles = walkFiles(agentsDir);
  const activeAgentFiles = [];
  for (const file of markdownFiles(agentsFiles)) {
    const pathFromAgents = relative(agentsDir, file).split(sep).join('/');
    if (pathFromAgents.startsWith('archive/') || pathFromAgents.startsWith('tmp/')) continue;
    if (!ACTIVE_AGENT_MARKDOWN.has(pathFromAgents)) {
      fail(relativePath(resolvedRoot, file), '活跃台账 Markdown 不在白名单');
    } else {
      activeAgentFiles.push(file);
    }
  }

  const archiveDir = join(agentsDir, 'archive');
  for (const file of walkFiles(archiveDir)) {
    const name = file.slice(dirname(file).length + 1);
    if (!name || !extname(name)) fail(relativePath(resolvedRoot, file), '归档文件必须有扩展名');
  }

  const docsDir = join(resolvedRoot, 'docs');
  const docsFiles = markdownFiles(walkFiles(docsDir));
  const mapDir = join(resolvedRoot, '.agents');
  const mapText = readText('.agents/map.md');
  const registeredDocs = new Set();
  for (const target of linkTargets(stripFences(mapText))) {
    if (isExternal(target)) continue;
    const pathPart = target.split('#', 1)[0];
    if (!pathPart) continue;
    let decodedPath;
    try {
      decodedPath = decodeURIComponent(pathPart);
    } catch {
      continue;
    }
    const absoluteTarget = resolve(mapDir, decodedPath);
    if (isInsideRoot(docsDir, absoluteTarget)) registeredDocs.add(relativePath(docsDir, absoluteTarget));
  }
  for (const file of docsFiles) {
    const pathFromDocs = relativePath(docsDir, file);
    if (!ALLOWED_DOCS_MARKDOWN.has(pathFromDocs)) {
      fail('docs/' + pathFromDocs, 'docs/ Markdown 不在单轨静态参考白名单');
      continue;
    }
    if (!registeredDocs.has(pathFromDocs)) {
      fail('.agents/map.md', 'docs/ 静态参考未在模块地图唯一登记：' + pathFromDocs);
    }
  }

  const stateText = readText('.agents/state.md');
  const stateLines = stateText.split(/\r?\n/).length - (stateText.endsWith('\n') ? 1 : 0);
  if (stateLines > 60) fail('.agents/state.md', '总行数 ' + stateLines + ' 超过 60 行');
  const stateHeadings = headings(stripFences(stateText));
  if (JSON.stringify(stateHeadings) !== JSON.stringify(STATE_HEADINGS)) {
    fail('.agents/state.md', '二级标题必须依序为：' + STATE_HEADINGS.join('、'));
  }

  const decisionHeadings = headings(stripFences(readText('.agents/decisions.md')));
  const decisionsValid = decisionHeadings.length === DECISION_PREFIXES.length &&
    decisionHeadings.every((heading, index) => DECISION_PREFIXES[index].test(heading));
  if (!decisionsValid) fail('.agents/decisions.md', '二级标题必须恰为严格二分：一、永久产品与交互红线；二、当前架构与技术契约');

  const mapHeadings = headings(stripFences(readText('.agents/map.md')));
  const seenMapHeadings = new Set();
  const duplicateMapHeadings = new Set();
  for (const heading of mapHeadings) {
    if (seenMapHeadings.has(heading)) duplicateMapHeadings.add(heading);
    seenMapHeadings.add(heading);
  }
  if (duplicateMapHeadings.size) fail('.agents/map.md', '二级标题重复：' + [...duplicateMapHeadings].join('、'));
  for (const [label, matches] of MAP_SECTIONS) {
    if (!mapHeadings.some(matches)) fail('.agents/map.md', '缺少必需章节：' + label);
  }

  const lessonsLines = stripFences(readText('.agents/LESSONS.md')).split(/\r?\n/);
  const lessonEntries = [];
  for (let lineIndex = 0; lineIndex < lessonsLines.length; lineIndex += 1) {
    const match = lessonsLines[lineIndex].match(/^##\s+(.+?)\s*$/);
    if (match) lessonEntries.push({ heading: match[1].trim(), lineIndex });
  }
  if (lessonEntries.length > 12) {
    fail('.agents/LESSONS.md', '教训条目数须在 0..=12，实际 ' + lessonEntries.length);
  }
  for (let index = 0; index < lessonEntries.length; index += 1) {
    const entry = lessonEntries[index];
    const expectedNumber = index + 1;
    const titlePattern = new RegExp('^' + expectedNumber + '\\.\\s+.+\\s+—\\s+Seen\\s+\\d+×\\s+\\d{4}-\\d{2}-\\d{2}$');
    if (!titlePattern.test(entry.heading)) {
      fail('.agents/LESSONS.md', '条目标题格式或序号无效：' + entry.heading);
    }
    const endLine = index + 1 < lessonEntries.length ? lessonEntries[index + 1].lineIndex : lessonsLines.length;
    const body = lessonsLines.slice(entry.lineIndex + 1, endLine).join('\n');
    for (const field of ['- **规则**：', '- **错因**：', '- **Done right**：']) {
      if (!body.includes(field)) fail('.agents/LESSONS.md', entry.heading + ' 缺少字段 ' + field);
    }
  }

  const activeLedgers = [...LEDGER_LINE_FILES].map((file) => join(resolvedRoot, file));
  const lineNumberFiles = [...docsFiles, ...activeLedgers, join(resolvedRoot, '.agents/specs/current-spec.md')];
  for (const file of lineNumberFiles) {
    if (!existsSync(file)) continue;
    for (const match of stripFences(readFileSync(file, 'utf8')).matchAll(LINE_REF)) {
      fail(relativePath(resolvedRoot, file), '不得写行号引用：' + match[0]);
    }
  }

  const pathScanFiles = [
    join(resolvedRoot, 'AGENTS.md'),
    ...activeLedgers,
    join(resolvedRoot, '.agents/specs/current-spec.md'),
    ...docsFiles,
  ];
  for (const file of pathScanFiles) {
    if (!existsSync(file)) continue;
    const source = stripFences(readFileSync(file, 'utf8'));
    for (const match of source.matchAll(/\x60([^\x60]+)\x60/g)) {
      const token = match[1].trim();
      const normalizedToken = normalizePathToken(token);
      if ((!PATH_PREFIX.test(normalizedToken) && !normalizedToken.startsWith('../')) || markerBeforeToken(source, match.index)) continue;
      for (const issue of resolveSourceToken(resolvedRoot, normalizedToken)) {
        fail(relativePath(resolvedRoot, file), issue + '（' + token + '）');
      }
    }
  }

  const markdownPaths = [
    ...markdownFiles(rootFiles.filter((entry) => entry.isFile()).map((entry) => join(resolvedRoot, entry.name))),
    ...activeAgentFiles,
    ...docsFiles,
  ];
  for (const file of markdownPaths) {
    const source = stripFences(readFileSync(file, 'utf8'));
    for (const match of source.matchAll(MACHINE_DRIVE_PATH)) {
      fail(relativePath(resolvedRoot, file), '不得包含本机绝对路径盘符：' + match[0]);
    }
  }
  checkMarkdownLinks(resolvedRoot, markdownPaths, fail);

  return { ok: failures.length === 0, failures, checkedDocsCount: docsFiles.length };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const result = checkDocs();
  if (result.ok) {
    console.log('[docs-check] 通过：' + result.checkedDocsCount + ' 篇文档，索引、台账 Schema、源码路径与链接检查均无问题。');
  } else {
    console.error('[docs-check] 失败 ' + result.failures.length + ' 项：');
    for (const failure of result.failures) console.error('  - ' + failure);
  }
  process.exit(result.ok ? 0 : 1);
}
