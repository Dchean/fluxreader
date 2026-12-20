// 设计系统与前后端契约静态门禁（FluxReader 2.0）：
// 1) 禁裸色值：src/ 下除 src/styles/tokens* 外禁止裸 #hex / rgb() / rgba() / hsl() / hsla()
// 2) 禁裸层级：src/ 下除 src/styles/tokens* 外禁止裸数字 z-index（仅允许 var(...) / auto / inherit / 0 / -1）
// 3) 禁死路标：src/ 与 src-tauri/src/ 禁止指向已废弃目录 .agents/notes/ 的失效注释
// 4) IPC 对齐：前端唯一 IPC 封装（src/contract/api.ts 或过渡期 src/lib/api.ts）与后端 generate_handler![] 命令双向一致，且前端无第二处 invoke 绕行
//
// 用法：
//   node ./tools/design-contract-check.mjs                              # 全量严格门禁（任一违例 exit 1）
//   node ./tools/design-contract-check.mjs --baseline                   # 输出当前违例基线统计（exit 0）
//   node ./tools/design-contract-check.mjs --only=ipc                   # 仅跑指定子项（tokens,zindex,notes,ipc 逗号分隔）
//   node ./tools/design-contract-check.mjs --scope=src/ui/,src/styles/  # 仅扫描匹配路径前缀的文件

import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, extname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const isBaseline = args.includes('--baseline');
const onlyArg = args.find((a) => a.startsWith('--only='));
const scopeArg = args.find((a) => a.startsWith('--scope='));
const scopePrefixes = scopeArg
  ? scopeArg
      .slice('--scope='.length)
      .split(',')
      .map((s) => s.trim().replace(/\\/g, '/'))
      .filter(Boolean)
  : null;
const inScope = (relPath) =>
  !scopePrefixes || scopePrefixes.some((prefix) => relPath === prefix || relPath.startsWith(prefix));
const activeChecks = new Set(
  onlyArg
    ? onlyArg
        .slice('--only='.length)
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean)
    : ['tokens', 'zindex', 'notes', 'ipc'],
);

const normRel = (abs) => relative(ROOT, abs).replace(/\\/g, '/');

function walkFiles(dir, exts) {
  if (!existsSync(dir)) return [];
  const out = [];
  const stack = [dir];
  while (stack.length) {
    const cur = stack.pop();
    for (const entry of readdirSync(cur, { withFileTypes: true })) {
      const full = join(cur, entry.name);
      if (entry.isDirectory()) {
        stack.push(full);
      } else if (!exts || exts.has(extname(entry.name))) {
        out.push(full);
      }
    }
  }
  return out.sort();
}

/** 剥离块注释与行注释（保留换行符使行号不变，跳过字符串字面量内的 // 与 /*） */
function stripCodeComments(src, isCss = false) {
  let out = '';
  let i = 0;
  const n = src.length;
  let quote = null;
  while (i < n) {
    const ch = src[i];
    const next = i + 1 < n ? src[i + 1] : '';
    if (quote) {
      out += ch;
      if (ch === '\\' && i + 1 < n) {
        out += src[i + 1];
        i += 2;
        continue;
      }
      if (ch === quote) quote = null;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || (!isCss && ch === '`')) {
      quote = ch;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === '/' && next === '*') {
      out += '  ';
      i += 2;
      while (i < n && !(src[i] === '*' && src[i + 1] === '/')) {
        out += src[i] === '\n' ? '\n' : ' ';
        i += 1;
      }
      if (i < n) {
        out += '  ';
        i += 2;
      }
      continue;
    }
    if (!isCss && ch === '/' && next === '/') {
      while (i < n && src[i] !== '\n') {
        out += ' ';
        i += 1;
      }
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

const isTokenSource = (relPath) =>
  relPath === 'src/styles/tokens.css' || relPath.startsWith('src/styles/tokens/');

const violations = {
  tokens: [],
  zindex: [],
  notes: [],
  ipc: [],
};

// 1) & 2) 裸色值与裸 z-index 检查
if (activeChecks.has('tokens') || activeChecks.has('zindex')) {
  const srcFiles = walkFiles(join(ROOT, 'src'), new Set(['.css', '.ts', '.tsx']));
  const HEX_RE = /(?<![&\w-])#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})\b/g;
  const FUNC_COLOR_RE = /\b(?:rgba?|hsla?)\s*\(/gi;
  const CSS_ZINDEX_RE = /\bz-index\s*:\s*([^;}]*)(?:;|}|$)/gi;
  const JSX_ZINDEX_RE = /\bzIndex\s*:\s*([^,}]*)(?:,|}|$)/g;

  const isAllowedZIndex = (rawVal) => {
    const v = rawVal.trim().replace(/^['"]|['"]$/g, '');
    if (v.startsWith('var(')) return true;
    if (/^(?:auto|inherit|initial|unset|revert|0|-1)(?:\s+!important)?$/i.test(v)) return true;
    return false;
  };

  for (const abs of srcFiles) {
    const rel = normRel(abs);
    if (!inScope(rel) || isTokenSource(rel)) continue;
    const isCss = rel.endsWith('.css');
    const raw = readFileSync(abs, 'utf8');
    const clean = stripCodeComments(raw, isCss);
    const lines = clean.split('\n');

    for (let idx = 0; idx < lines.length; idx++) {
      const line = lines[idx];
      const lineNo = idx + 1;

      if (activeChecks.has('tokens')) {
        for (const m of line.matchAll(HEX_RE)) {
          violations.tokens.push(`${rel}:${lineNo} 裸十六进制色值 ${m[0]}`);
        }
        for (const m of line.matchAll(FUNC_COLOR_RE)) {
          violations.tokens.push(`${rel}:${lineNo} 裸颜色函数 ${m[0]})`);
        }
      }
    }

    if (activeChecks.has('zindex')) {
      const zIndexPattern = isCss ? CSS_ZINDEX_RE : JSX_ZINDEX_RE;
      for (const match of clean.matchAll(zIndexPattern)) {
        if (isAllowedZIndex(match[1])) continue;
        const lineNo = clean.slice(0, match.index).split('\n').length;
        const lineStart = clean.lastIndexOf('\n', match.index - 1) + 1;
        const column = Array.from(clean.slice(lineStart, match.index)).length + 1;
        const kind = isCss ? 'z-index' : 'JSX zIndex';
        violations.zindex.push(
          `${rel}:${lineNo}:${column} 裸 ${kind} 值 "${match[1].trim()}"`,
        );
      }
    }
  }
}

// 3) 死路标 .agents/notes/ 检查
if (activeChecks.has('notes')) {
  const codeFiles = [
    ...walkFiles(join(ROOT, 'src'), new Set(['.ts', '.tsx', '.css'])),
    ...walkFiles(join(ROOT, 'src-tauri', 'src'), new Set(['.rs', '.sql'])),
  ];
  for (const abs of codeFiles) {
    const rel = normRel(abs);
    if (!inScope(rel)) continue;
    const lines = readFileSync(abs, 'utf8').split('\n');
    for (let idx = 0; idx < lines.length; idx++) {
      if (lines[idx].includes('.agents/notes/')) {
        violations.notes.push(`${rel}:${idx + 1} 残留失效路标 .agents/notes/`);
      }
    }
  }
}

// 4) 前后端 IPC 命令集合双向一致性检查
if (activeChecks.has('ipc')) {
  const libRsPath = join(ROOT, 'src-tauri', 'src', 'lib.rs');
  const contractApiPath = join(ROOT, 'src', 'contract', 'api.ts');
  const legacyApiPath = join(ROOT, 'src', 'lib', 'api.ts');
  const apiPath = existsSync(contractApiPath) ? contractApiPath : legacyApiPath;
  const apiRel = normRel(apiPath);

  if (!existsSync(libRsPath)) {
    violations.ipc.push('缺少 src-tauri/src/lib.rs');
  } else if (!existsSync(apiPath)) {
    violations.ipc.push('缺少前端唯一 IPC 封装文件 (src/contract/api.ts 或 src/lib/api.ts)');
  } else {
    const libRsClean = stripCodeComments(readFileSync(libRsPath, 'utf8'), false);
    const handlerMatch = libRsClean.match(/generate_handler!\s*\[([\s\S]*?)\]/);
    const rustCmds = new Set();
    if (!handlerMatch) {
      violations.ipc.push('src-tauri/src/lib.rs 未找到 tauri::generate_handler![...]');
    } else {
      for (const entry of handlerMatch[1].split(',')) {
        const trimmed = entry.trim();
        if (!trimmed) continue;
        const fnName = trimmed.split('::').pop().trim();
        if (fnName) rustCmds.add(fnName);
      }
    }

    const apiClean = stripCodeComments(readFileSync(apiPath, 'utf8'), false);
    const feCmds = new Set();
    const CALL_RE = /\b(?:inv|mount|invoke|callIpc|ipcInvoke)(?:<[^>]*>)?\s*\(\s*['"]([a-z0-9_]+)['"]/g;
    for (const m of apiClean.matchAll(CALL_RE)) {
      feCmds.add(m[1]);
    }

    for (const cmd of [...feCmds].sort()) {
      if (!rustCmds.has(cmd)) {
        violations.ipc.push(`${apiRel} 调用了后端未注册的 IPC 命令: "${cmd}"`);
      }
    }
    for (const cmd of [...rustCmds].sort()) {
      if (!feCmds.has(cmd)) {
        violations.ipc.push(`src-tauri/src/lib.rs 注册了前端未封装的冗余/幽灵 IPC 命令: "${cmd}"`);
      }
    }

    const TAURI_IMPORT_RE = /@tauri-apps\/[a-z0-9_/-]+/g;
    const TAURI_GLOBAL_RE = /\b__TAURI(?:_INTERNALS)?__\b/g;
    for (const abs of walkFiles(join(ROOT, 'src'), new Set(['.ts', '.tsx']))) {
      const rel = normRel(abs);
      if (rel === apiRel) continue;
      const content = stripCodeComments(readFileSync(abs, 'utf8'), false);
      const globalHits = new Set(content.match(TAURI_GLOBAL_RE) ?? []);
      for (const sym of [...globalHits].sort()) {
        violations.ipc.push(`${rel} 绕过 ${apiRel}::isTauri() 直接访问了全局符号 ${sym}`);
      }
      const hits = new Set(content.match(TAURI_IMPORT_RE) ?? []);
      if (hits.size === 0) continue;
      if (rel === 'src/lib/external.ts') {
        for (const pkg of [...hits].sort()) {
          if (pkg !== '@tauri-apps/plugin-opener') {
            violations.ipc.push(`${rel} 仅允许引用 @tauri-apps/plugin-opener，禁止引用 ${pkg}`);
          }
        }
        continue;
      }
      for (const pkg of [...hits].sort()) {
        violations.ipc.push(`${rel} 绕过 ${apiRel} 直接引用了 ${pkg}`);
      }
    }
  }
}

const summary = [
  ['tokens (裸色值)', violations.tokens],
  ['zindex (裸层级)', violations.zindex],
  ['notes (失效路标)', violations.notes],
  ['ipc (命令对齐)', violations.ipc],
];

const total = summary.reduce((acc, [, list]) => acc + list.length, 0);

if (isBaseline) {
  console.log('[design-contract-check] 当前基线快照（--baseline 模式）：');
  for (const [label, list] of summary) {
    console.log(`  - ${label}: ${list.length} 处`);
    for (const item of list.slice(0, 5)) {
      console.log(`      · ${item}`);
    }
    if (list.length > 5) {
      console.log(`      · ... 其余 ${list.length - 5} 处`);
    }
  }
  console.log(`[design-contract-check] 基线合计待清零项：${total} 处。`);
  process.exit(0);
}

if (total > 0) {
  console.error(`[design-contract-check] 失败，共 ${total} 处违例：`);
  for (const [label, list] of summary) {
    if (!list.length) continue;
    console.error(`  [${label}] (${list.length} 处):`);
    for (const item of list.slice(0, 25)) {
      console.error(`    - ${item}`);
    }
    if (list.length > 25) {
      console.error(`    - ... 其余 ${list.length - 25} 处`);
    }
  }
  process.exit(1);
}

console.log(
  `[design-contract-check] 通过（检查项: ${[...activeChecks].join(', ')}，0 违例）。`,
);
