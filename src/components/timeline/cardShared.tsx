import type { ReactNode } from 'react';
import type { AiCacheStatus, selectAiProductState } from '../../store';
import { Badge } from '../../ui';
import ctrl from '../controls.module.css';

export function LocalOnlyBadge() {
  return (
    <Badge
      variant="local"
      data-testid="local-only-badge"
      title="该条目为本机直连抓取，同步服务尚未收录"
      style={{ whiteSpace: 'nowrap', flexShrink: 0, padding: '1px 6px' }}
    >
      仅本地
    </Badge>
  );
}

export function CardTranslationStatus({
  translatingCard,
  translateError,
  translationState,
  translationSegments,
  retryButton,
  onTranslate,
  onClear,
}: {
  translatingCard: boolean | undefined;
  translateError: string;
  translationState: ReturnType<typeof selectAiProductState>;
  translationSegments: AiCacheStatus['translationSegments'] | null;
  retryButton: ReactNode;
  onTranslate: () => void;
  onClear: () => void;
}) {
  return (
    <>
      {translatingCard ? <span>翻译中…</span> : null}
      {translateError ? (
        <div className={ctrl['ai-error-row']}>
          <span className={ctrl['ai-error-text']} title={translateError}>翻译失败：{translateError}</span>
          {retryButton}
        </div>
      ) : null}
      {translationState === 'stale' ? (
        <div className={ctrl['ai-state-row']}>
          <span
            className={ctrl['ai-unverified-tag']}
            title="该译文与当前模型/提示词/正文不匹配（或没有缓存签名）——重新生成后更新为已验证版本"
          >
            已过期
          </span>
          <button className={ctrl['ai-retry-btn']} onClick={onTranslate}>重新生成</button>
        </div>
      ) : null}
      {translationState === 'partial' && translationSegments ? (
        <div className={ctrl['ai-state-row']}>
          <span className={ctrl['ai-partial-hint']}>
            部分完成（已完成 {translationSegments.completed}/{translationSegments.total} 段）
          </span>
          <button className={ctrl['ai-retry-btn']} onClick={onTranslate}>继续</button>
          <button
            className={ctrl['ai-retry-btn']}
            title="删除本机保存的全部分段进度与整篇译文，之后重新生成从零开始"
            onClick={onClear}
          >
            清除
          </button>
        </div>
      ) : null}
    </>
  );
}
