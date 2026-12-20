import type { ReactElement } from 'react';
import type { SettingsTabId } from '../../store/types';
import { Icons } from '../icons';

export const TAB_META: { id: SettingsTabId; title: string; subtitle: string; icon: () => ReactElement }[] = [
  { id: 'general', title: '通用', subtitle: '订阅源刷新、默认行为、启动方式', icon: Icons.settings },
  { id: 'reading', title: '外观与阅读', subtitle: '深浅主题、调色盘、正文字体、版面与打开方式', icon: Icons.appearance },
  { id: 'feeds', title: '订阅', subtitle: '分类管理、内容布局绑定、AI规则', icon: Icons.rss },
  { id: 'sync', title: '同步', subtitle: '同步服务连接、双向增量同步', icon: Icons.refresh },
  { id: 'ai', title: 'AI服务', subtitle: '模型端点配置、连通性探测、自定义提示词', icon: Icons.spark },
  { id: 'about', title: '数据与关于', subtitle: '便携备份、缓存清理、快捷键与版本信息', icon: Icons.info },
];

export const PALETTES = [
  { id: 'blue', name: '幻境蓝', color: 'var(--palette-swatch-blue)' },
  { id: 'zinc', name: '锌灰', color: 'var(--palette-swatch-zinc)' },
  { id: 'purple', name: '堇紫', color: 'var(--palette-swatch-purple)' },
  { id: 'emerald', name: '翡翠', color: 'var(--palette-swatch-emerald)' },
  { id: 'terracotta', name: '赤陶', color: 'var(--palette-swatch-terracotta)' },
] as const;

/* 字体选项：一律用系统本地字体，不依赖 CDN webfont。
   Windows 优先回退链：UI 走 Segoe UI Variable → Segoe UI → 微软雅黑；
   等宽走 Cascadia Mono → Consolas（JetBrains Mono 非系统字体，移除）。 */
export const FONT_OPTIONS = [
  { value: '"Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif', label: '系统默认 (Segoe UI / 微软雅黑)' },
  { value: '"Microsoft YaHei", "PingFang SC", system-ui, sans-serif', label: '微软雅黑 / 苹方 (无衬线)' },
  { value: 'Georgia, Cambria, "Times New Roman", serif', label: 'Georgia (优雅衬线)' },
  { value: '"SimSun", "Songti SC", "Source Han Serif SC", serif', label: '宋体 / 思源宋体 (中文衬线)' },
  { value: '"Cascadia Mono", Consolas, monospace', label: 'Cascadia / Consolas (等宽代码)' },
];

/** 不使用 AI 功能的布局：image（画廊·纯图）与 podcast（播客·音频）布局
 *  的卡片不渲染摘要/翻译内容——设置页对这类布局隐藏自动摘要/自动翻译
 *  开关，避免无效开关误导（article/notification 用摘要+翻译，social 用翻译）。 */
export const LAYOUT_NO_AI: ReadonlySet<string> = new Set(['image', 'podcast']);

/** 待确认的删除目标（null = 无确认弹窗） */
export interface PendingDelete {
  kind: 'category' | 'feed';
  catId: string;
  catName: string;
  feedId?: string;
  feedName?: string;
}

export interface AiConfigState {
  baseUrl: string;
  apiKey: string;
  model: string;
  summaryPrompt: string;
  translatePrompt: string;
}

export const CACHE_PERIODS = [
  { days: 7, label: '1 周' },
  { days: 30, label: '1 个月' },
  { days: 90, label: '3 个月' },
  { days: 365, label: '1 年' },
  { days: 3650, label: '全部' },
];
