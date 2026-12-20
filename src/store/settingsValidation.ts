import type {
  BootstrapSettingsSchemaDto,
  DefaultPromptsDto,
  SettingValueRule,
} from '../lib/api';
import {
  DEFAULT_OPEN_MODES,
  PALETTE_THEMES,
  STARTUP_VIEWS,
  SYNC_MODES,
  THEME_MODES,
} from '../types';
import type { SettingsState } from './types';

/* ============================================================
   设置项的运行时校验与 app_bootstrap 元数据单点消费（纯无状态模块）。
   - 有后端 settingsSchema（settings.length > 0）时以后端契约为唯一权威表；
   - 未 bootstrap / SSR / 空测试夹具态回退冷启动规则与默认值；
   - 零模块级可变状态，彻底规避测试 loader 双实例分叉。
   ============================================================ */

/** 列表列宽度的冷启动兜底区间（非空 settingsSchema 下以 schema 为准）。 */
export const LIST_WIDTH_RANGE = [280, 420] as const;

export type NumericSettingKey =
  | 'refreshInterval'
  | 'fetchConcurrency'
  | 'fontSize'
  | 'lineHeight'
  | 'maxWidth'
  | 'listWidth'
  | 'readBodyRetentionDays';

/** 数值设置项的冷启动允许区间 [min, max]，与后端 contract/settings.rs 同口径。 */
const NUMERIC_RANGES: Record<NumericSettingKey, readonly [number, number]> = {
  refreshInterval: [5, 720],
  fetchConcurrency: [1, 16],
  fontSize: [13, 24],
  lineHeight: [130, 240],
  maxWidth: [560, 1100],
  listWidth: [LIST_WIDTH_RANGE[0], LIST_WIDTH_RANGE[1]],
  readBodyRetentionDays: [0, 3650],
};

/** 29 项冷启动默认设置（有非空 settingsSchema 时由 getDefaultSettingsFromSchema 覆盖）。 */
export const DEFAULT_APP_SETTINGS: SettingsState = {
  autoRefresh: true,
  refreshInterval: 30,
  fetchConcurrency: 4,
  markReadOnOpen: true,
  markReadOnScrollBottom: false,
  markReadOnScrollOut: false,
  autoStart: false,
  startupView: 'unread',
  hideReadOnStartup: true,
  themeMode: 'dark',
  palette: 'blue',
  fontFamily: '"Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif',
  fontSize: 16,
  lineHeight: 180,
  maxWidth: 860,
  listWidth: 320,
  showReadTime: true,
  defaultOpenMode: 'rss',
  articleAutoSummary: false,
  articleAutoTranslate: false,
  socialAutoTranslate: false,
  notificationAutoSummary: false,
  notificationAutoTranslate: false,
  closeToTray: true,
  closePromptShown: false,
  notifyOnNewArticles: false,
  autoSync: true,
  syncMode: 'follow_remote',
  readBodyRetentionDays: 0,
};

const FALLBACK_DEVICE_SETTING_KEYS: ReadonlySet<keyof SettingsState> = new Set([
  'autoStart',
  'closePromptShown',
]);

/** 冷启动默认 AI 提示词兜底（仅在 app_bootstrap 未下发或空串时回退）。 */
const FALLBACK_DEFAULT_PROMPTS = {
  summary: '你是一名资讯编辑。请用简洁的中文总结这篇文章，输出 3-5 个要点，每个要点一行，以 - 开头。不要重复文章标题。',
  translate: '你是一名专业译者。请把用户提供的 HTML 片段翻译成简体中文：保留所有 HTML 标签和属性原样不动，只翻译标签内的文本内容。直接输出翻译后的 HTML，不要任何解释或代码块包裹。',
} as const;

const isBool = (v: unknown): boolean => typeof v === 'boolean';
const oneOf = (allowed: readonly unknown[]) => (v: unknown): boolean => allowed.includes(v);
const inIntRange = (range: readonly [number, number]) => (v: unknown): boolean =>
  typeof v === 'number' && Number.isInteger(v) && v >= range[0] && v <= range[1];
const isNonEmptyString = (v: unknown): boolean => typeof v === 'string' && v.trim().length > 0;

function matchesRule(rule: SettingValueRule, value: unknown): boolean {
  switch (rule.type) {
    case 'boolean':
      return typeof value === 'boolean';
    case 'number':
      if (typeof value !== 'number' || !Number.isFinite(value)) return false;
      if (rule.integer && !Number.isInteger(value)) return false;
      return value >= rule.min && value <= rule.max;
    case 'string':
      if (typeof value !== 'string') return false;
      return rule.nonEmpty ? value.trim().length > 0 : true;
    case 'enum':
      return typeof value === 'string' && rule.values.includes(value);
  }
}

/** 每个设置键的冷启动校验器（与 SettingsState 29 键 1:1 编译期锁定）。 */
export const SETTINGS_VALIDATORS: Record<keyof SettingsState, (v: unknown) => boolean> = {
  autoRefresh: isBool,
  refreshInterval: inIntRange(NUMERIC_RANGES.refreshInterval),
  fetchConcurrency: inIntRange(NUMERIC_RANGES.fetchConcurrency),
  markReadOnOpen: isBool,
  markReadOnScrollBottom: isBool,
  markReadOnScrollOut: isBool,
  autoStart: isBool,
  startupView: oneOf(STARTUP_VIEWS),
  hideReadOnStartup: isBool,
  themeMode: oneOf(THEME_MODES),
  palette: oneOf(PALETTE_THEMES),
  fontFamily: isNonEmptyString,
  fontSize: inIntRange(NUMERIC_RANGES.fontSize),
  lineHeight: inIntRange(NUMERIC_RANGES.lineHeight),
  maxWidth: inIntRange(NUMERIC_RANGES.maxWidth),
  listWidth: inIntRange(NUMERIC_RANGES.listWidth),
  showReadTime: isBool,
  defaultOpenMode: oneOf(DEFAULT_OPEN_MODES),
  articleAutoSummary: isBool,
  articleAutoTranslate: isBool,
  socialAutoTranslate: isBool,
  notificationAutoSummary: isBool,
  notificationAutoTranslate: isBool,
  closeToTray: isBool,
  closePromptShown: isBool,
  notifyOnNewArticles: isBool,
  autoSync: isBool,
  syncMode: oneOf(SYNC_MODES),
  readBodyRetentionDays: inIntRange(NUMERIC_RANGES.readBodyRetentionDays),
};

/** 单个键值是否合法；非空 settingsSchema 为唯一权威表，未知键一律拒绝。 */
export function isValidSetting(
  key: string,
  value: unknown,
  schema?: BootstrapSettingsSchemaDto | null,
): boolean {
  if (schema && schema.settings.length > 0) {
    const desc = schema.settings.find((item) => item.key === key);
    return desc ? matchesRule(desc.rule, value) : false;
  }
  const validate = Object.prototype.hasOwnProperty.call(SETTINGS_VALIDATORS, key)
    ? SETTINGS_VALIDATORS[key as keyof SettingsState]
    : undefined;
  return validate ? validate(value) : false;
}

/** 过滤一份设置补丁：只保留「已知键 + 校验通过」的项（写路径与读回路径共用）。 */
export function sanitizeSettingsPatch(
  patch: Record<string, unknown>,
  schema?: BootstrapSettingsSchemaDto | null,
): Partial<SettingsState> {
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(patch)) {
    if (isValidSetting(k, v, schema)) out[k] = v;
  }
  return out as Partial<SettingsState>;
}

/** 读取数值设置项的允许区间：非空 settingsSchema 优先，未 bootstrap 回退冷启动表。 */
export function getSettingNumericRange(
  schema: BootstrapSettingsSchemaDto | null | undefined,
  key: NumericSettingKey,
): readonly [number, number] {
  if (schema && schema.settings.length > 0) {
    const desc = schema.settings.find((item) => item.key === key);
    if (desc?.rule.type === 'number') {
      return [desc.rule.min, desc.rule.max];
    }
  }
  return NUMERIC_RANGES[key];
}

/** 读边界归一：按当前权威区间夹取 listWidth，避免持久化越界值导致显示分裂。 */
export function normalizeStoredSettings<T extends Record<string, unknown>>(
  values: T,
  schema?: BootstrapSettingsSchemaDto | null,
): T {
  const width = values.listWidth;
  if (typeof width === 'number' && Number.isFinite(width)) {
    const [minWidth, maxWidth] = getSettingNumericRange(schema, 'listWidth');
    return {
      ...values,
      listWidth: Math.min(maxWidth, Math.max(minWidth, Math.round(width))),
    } as T;
  }
  return values;
}

/** 由非空 settingsSchema 派生默认设置，空/未 bootstrap 回退冷启动默认表。 */
export function getDefaultSettingsFromSchema(
  schema?: BootstrapSettingsSchemaDto | null,
): SettingsState {
  const next: Record<string, unknown> = { ...DEFAULT_APP_SETTINGS };
  if (schema && schema.settings.length > 0) {
    for (const desc of schema.settings) {
      if (Object.prototype.hasOwnProperty.call(SETTINGS_VALIDATORS, desc.key)
        && matchesRule(desc.rule, desc.defaultValue)) {
        next[desc.key] = desc.defaultValue;
      }
    }
  }
  return next as unknown as SettingsState;
}

/** 由非空 settingsSchema 派生本机作用域键集（便携恢复时保留不重置）。 */
export function getDeviceSettingKeys(
  schema?: BootstrapSettingsSchemaDto | null,
): ReadonlySet<keyof SettingsState> {
  if (!schema || schema.settings.length === 0) return FALLBACK_DEVICE_SETTING_KEYS;
  const keys = new Set<keyof SettingsState>();
  for (const desc of schema.settings) {
    if (desc.scope === 'device' && Object.prototype.hasOwnProperty.call(SETTINGS_VALIDATORS, desc.key)) {
      keys.add(desc.key as keyof SettingsState);
    }
  }
  return keys;
}

/** 解析默认 AI 提示词：后端 app_bootstrap 非空串优先，空串或未 bootstrap 回退兜底。 */
export function resolveDefaultPrompts(
  prompts?: DefaultPromptsDto | null,
): { summary: string; translate: string } {
  const summary = prompts?.summaryPrompt?.trim() ? prompts.summaryPrompt : FALLBACK_DEFAULT_PROMPTS.summary;
  const translate = prompts?.translatePrompt?.trim() ? prompts.translatePrompt : FALLBACK_DEFAULT_PROMPTS.translate;
  return { summary, translate };
}
