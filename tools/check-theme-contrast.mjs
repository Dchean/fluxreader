import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const PALETTES = ['blue', 'zinc', 'purple', 'emerald', 'terracotta'];
const MODES = ['light', 'dark'];
const SURFACES = ['base', 'sidebar', 'timeline', 'reader', 'card', 'hover', 'selected', 'elevated'];
const SEMANTICS = ['local-badge', 'status-info', 'status-warning', 'status-danger', 'status-success'];

function parseRules(source) {
  return Array.from(source.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]+)\{([^{}]*)\}/g), ([, selector, body]) => ({
    selector: selector.trim(),
    variables: Object.fromEntries(Array.from(body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g),
      ([, name, value]) => [name, value.trim()])),
  }));
}

function resolveVariable(variables, name, seen = new Set()) {
  if (seen.has(name)) throw new Error(`循环令牌引用 ${name}`);
  const value = variables[name];
  if (!value) throw new Error(`缺少令牌 ${name}`);
  const reference = value.match(/^var\((--[\w-]+)\)$/);
  if (!reference) return value;
  return resolveVariable(variables, reference[1], new Set([...seen, name]));
}

function parseColor(value) {
  const hex = value.match(/^#([\da-f]{3}|[\da-f]{6})$/i)?.[1];
  if (hex) {
    const expanded = hex.length === 3 ? [...hex].map(digit => digit + digit).join('') : hex;
    return [0, 2, 4].map(offset => Number.parseInt(expanded.slice(offset, offset + 2), 16) / 255);
  }
  throw new Error(`核心对比度令牌需要不透明 hex 色值，收到 ${value}`);
}

function luminance(color) {
  const linear = parseColor(color).map(channel => channel <= 0.04045
    ? channel / 12.92
    : ((channel + 0.055) / 1.055) ** 2.4);
  return linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722;
}

export function contrastRatio(foreground, background) {
  const first = luminance(foreground);
  const second = luminance(background);
  return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
}

export function checkThemes(tokenDirectory = resolve(ROOT, 'src/styles/tokens')) {
  const rules = ['base.css', 'themes.css'].flatMap(file =>
    parseRules(readFileSync(resolve(tokenDirectory, file), 'utf8')));
  const pairs = SURFACES.flatMap(surface => ['primary', 'secondary', 'tertiary', 'accent'].map(level =>
    [`--foreground-${level}`, `--surface-${surface}`, 4.5]));
  pairs.push(
    ['--nav-selected-text', '--nav-selected-bg', 4.5],
    ['--accent-fg', '--accent', 4.5],
    ['--button-primary-text', '--button-primary-bg', 4.5],
    ['--button-danger-text', '--button-danger-bg', 4.5],
    ['--foreground-accent', '--surface-accent', 4.5],
    ['--foreground-secondary', '--surface-muted', 4.5],
    ['--nav-selected-bg', '--surface-sidebar', 3],
    ...SURFACES.map(surface => ['--accent', '--surface-' + surface, 3]),
    ...SURFACES.flatMap(surface => [
      ['--border-control', `--surface-${surface}`, 3],
      ['--focus-ring', `--surface-${surface}`, 3],
    ]),
    ...SEMANTICS.flatMap(semantic => [
      [`--${semantic}-text`, `--${semantic}-bg`, 4.5],
      [`--${semantic}-border`, `--${semantic}-bg`, 3],
    ]),
  );
  const failures = [];
  const themes = [];
  for (const mode of MODES) {
    for (const palette of PALETTES) {
      const theme = `${mode}/${palette}`;
      const expected = `:root[data-theme="${mode}"][data-palette="${palette}"]`;
      if (!rules.some(rule => rule.selector === expected)) {
        failures.push(`${theme} 缺少独立主题定义`);
        continue;
      }
      const variables = {};
      for (const rule of rules) {
        if ([':root', `:root[data-theme="${mode}"]`, expected].includes(rule.selector)) {
          Object.assign(variables, rule.variables);
        }
      }
      const measurements = pairs.map(([foreground, background, minimum]) => {
        const ratio = contrastRatio(resolveVariable(variables, foreground), resolveVariable(variables, background));
        if (ratio < minimum) {
          failures.push(`${theme} ${foreground} / ${background} = ${ratio.toFixed(3)}，要求 ≥ ${minimum}`);
        }
        return { foreground, background, minimum, ratio };
      });
      themes.push({
        theme,
        minimumText: Math.min(...measurements.filter(pair => pair.minimum === 4.5).map(pair => pair.ratio)),
        minimumBoundary: Math.min(...measurements.filter(pair => pair.minimum === 3).map(pair => pair.ratio)),
        measurements,
      });
    }
  }
  return { themes, failures };
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const { themes, failures } = checkThemes();
  for (const theme of themes) {
    console.log(`${theme.theme.padEnd(18)} 文字最低 ${theme.minimumText.toFixed(3)}:1  边界最低 ${theme.minimumBoundary.toFixed(3)}:1  ${theme.measurements.length} 组配对`);
  }
  for (const failure of failures) console.error(failure);
  console.log(`${themes.length}/10 套主题，${failures.length} 项未达标`);
  process.exitCode = failures.length === 0 && themes.length === 10 ? 0 : 1;
}
