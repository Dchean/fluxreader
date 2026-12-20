import { useAppStore } from '../../store';
import { getSettingNumericRange } from '../../store/settingsValidation';
import { Dropdown, SettingRow, Switch } from '../../ui';
import { FONT_OPTIONS } from './shared';
import styles from '../Settings.module.css';

/* ---------- TAB 3: 阅读 ---------- */

export function ReadingTab() {
  const settings = useAppStore((s) => s.settings);
  const settingsSchema = useAppStore((s) => s.settingsSchema);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const [fontSizeMin, fontSizeMax] = getSettingNumericRange(settingsSchema, 'fontSize');
  const [lineHeightMin, lineHeightMax] = getSettingNumericRange(settingsSchema, 'lineHeight');
  const [maxWidthMin, maxWidthMax] = getSettingNumericRange(settingsSchema, 'maxWidth');

  return (
    <>
      <div className={styles['settings-group-title']}>字体</div>
      <SettingRow title="正文字体">
        <Dropdown
          width={200}
          value={settings.fontFamily}
          onChange={(v) => updateSettings({ fontFamily: v })}
          options={FONT_OPTIONS}
        />
      </SettingRow>
      <SettingRow title="字号">
        <div className={styles['range-slider-wrap']}>
          <input
            type="range"
            aria-label="字号"
            min={fontSizeMin}
            max={fontSizeMax}
            value={settings.fontSize}
            className={styles['range-input']}
            onChange={(e) => updateSettings({ fontSize: Number(e.target.value) })}
          />
          <span className={styles['range-value-tag']}>{settings.fontSize}px</span>
        </div>
      </SettingRow>
      <SettingRow title="行高">
        <div className={styles['range-slider-wrap']}>
          <input
            type="range"
            aria-label="行高"
            min={lineHeightMin}
            max={lineHeightMax}
            value={settings.lineHeight}
            className={styles['range-input']}
            onChange={(e) => updateSettings({ lineHeight: Number(e.target.value) })}
          />
          <span className={styles['range-value-tag']}>{settings.lineHeight}%</span>
        </div>
      </SettingRow>

      <div className={styles['settings-group-title']}>版面</div>
      <SettingRow title="正文最大宽度">
        <div className={styles['range-slider-wrap']}>
          <input
            type="range"
            aria-label="正文最大宽度"
            min={maxWidthMin}
            max={maxWidthMax}
            step={20}
            value={settings.maxWidth}
            className={styles['range-input']}
            onChange={(e) => updateSettings({ maxWidth: Number(e.target.value) })}
          />
          <span className={styles['range-value-tag']}>{settings.maxWidth}px</span>
        </div>
      </SettingRow>
      <SettingRow title="显示预计阅读时间">
        <Switch checked={settings.showReadTime} onCheckedChange={(v) => updateSettings({ showReadTime: v })} />
      </SettingRow>

      <div className={styles['settings-group-title']}>自动 AI · 布局默认</div>
      <SettingRow title="文章摘要">
        <Switch aria-label="文章自动摘要" checked={settings.articleAutoSummary} onCheckedChange={(v) => updateSettings({ articleAutoSummary: v })} />
      </SettingRow>
      <SettingRow title="文章翻译">
        <Switch aria-label="文章自动翻译" checked={settings.articleAutoTranslate} onCheckedChange={(v) => updateSettings({ articleAutoTranslate: v })} />
      </SettingRow>
      <SettingRow title="社交翻译">
        <Switch aria-label="社交自动翻译" checked={settings.socialAutoTranslate} onCheckedChange={(v) => updateSettings({ socialAutoTranslate: v })} />
      </SettingRow>
      <SettingRow title="通知摘要">
        <Switch aria-label="通知自动摘要" checked={settings.notificationAutoSummary} onCheckedChange={(v) => updateSettings({ notificationAutoSummary: v })} />
      </SettingRow>
      <SettingRow title="通知翻译">
        <Switch aria-label="通知自动翻译" checked={settings.notificationAutoTranslate} onCheckedChange={(v) => updateSettings({ notificationAutoTranslate: v })} />
      </SettingRow>

      <div className={styles['settings-group-title']}>打开方式</div>
      <SettingRow title="默认打开方式" description="遇到部分未提供全文的 RSS 订阅源时自动执行正文提取">
        <Dropdown
          width={140}
          value={settings.defaultOpenMode}
          onChange={(v) => updateSettings({ defaultOpenMode: v as 'rss' | 'fulltext' })}
          options={[
            { value: 'rss', label: 'RSS 正文' },
            { value: 'fulltext', label: '自动全文' },
          ]}
        />
      </SettingRow>
    </>
  );
}
