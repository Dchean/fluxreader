import { useEffect, useRef, useState } from 'react';
import { useShallow } from 'zustand/react/shallow';
import { useAppStore, selectArticleBody, selectReaderFulltextAction, selectAiProductState, selectAiCacheStatus, selectAiStatusInput, selectFeedConfig } from '../store';
import { Icons } from './icons';
import { formatRelativeTime } from '../lib/format';
import { handleArticleLinkClick, isHttpUrl, openExternalWithFeedback } from '../lib/external';
import { originalProseImage } from './useProseImages';
import { useEnteringClass } from './useEnteringClass';
import { ReaderProse } from './ReaderProse';
import { HydrateFailure } from './HydrateFailure';
import { useReaderAutomaticAi } from './useAutomaticAi';
import styles from './Reader.module.css';
import ctrl from './controls.module.css';

/* ============================================================
   Reader —— 右侧沉浸阅读器
   正文结构：顶栏(状态操作) → 源Badge → 标题 → 作者/时间 → 阅读功能工具栏 → AI摘要卡 → 正文
   ============================================================ */

export function Reader() {
  const isShowingTranslatedProse = useAppStore((s) => s.isShowingTranslatedProse);
  /* TASK-065 N11：该文章的译文当前是否为未消毒流式产物（决定渲染路径） */
  const rawStream = useAppStore((s) => (s.activeArticleId ? s.rawTranslatedIds[s.activeArticleId] : undefined));
  const isRawRenderMode = useAppStore((s) => s.isRawRenderMode);
  const showFulltext = useAppStore((s) => s.showFulltext);
  /* F4：按当前文章 id 判定生成态，避免别的文章在生成时本文章误显「生成中」 */
  const summaryGenerating = useAppStore(
    (s) => (s.activeArticleId ? s.summarizingIds[s.activeArticleId] === true : false),
  );
  const translating = useAppStore((s) => s.translating);
  const settings = useAppStore((s) => s.settings);
  const openLightbox = useAppStore((s) => s.openLightbox);
  const libraryGeneration = useAppStore(s => s.libraryGeneration);
  const libraryRestoreBusy = useAppStore(s => s.libraryRestoreBusy);
  const playPodcastEpisode = useAppStore((s) => s.playPodcastEpisode);
  const player = useAppStore((s) => s.player);

  const toggleCurrentReadStatus = useAppStore((s) => s.toggleCurrentReadStatus);
  const toggleCurrentStar = useAppStore((s) => s.toggleCurrentStar);
  const toggleReaderRenderMode = useAppStore((s) => s.toggleReaderRenderMode);
  const toggleReaderFulltext = useAppStore((s) => s.toggleReaderFulltext);
  const extractCurrentArticle = useAppStore((s) => s.extractCurrentArticle);
  const toggleReaderTranslation = useAppStore((s) => s.toggleReaderTranslation);
  const triggerReaderSummary = useAppStore((s) => s.triggerReaderSummary);
  const clearAiProduct = useAppStore((s) => s.clearAiProduct);
  const dataMode = useAppStore((s) => s.dataMode);
  const showToast = useAppStore((s) => s.showToast);

  /* find() 返回既有元素引用（稳定）；config 返回新对象 → useShallow */
  const art = useAppStore((s) =>
    s.activeArticleId ? s.entries.find((a) => a.id === s.activeArticleId) ?? null : null,
  );
  /* OPT-013 B3：五态单点真值（生成中/部分完成/失败/完整/已过期）——Reader 与
     卡片都经 selectAiProductState 消费，不在组件内复制判定逻辑。partial 的分段
     进度取自同一份校验状态缓存（aiStatusById）。 */
  const translationState = useAppStore((s) => (art ? selectAiProductState(s, art.id, 'translation') : null));
  const summaryState = useAppStore((s) => (art ? selectAiProductState(s, art.id, 'summary') : null));
  const translationSegments = useAppStore((s) =>
    (art ? selectAiCacheStatus(s, art.id)?.translationSegments ?? null : null),
  );
  const aiStatusInput = useAppStore(useShallow((s) => selectAiStatusInput(s, s.activeArticleId ?? '')));
  /* TASK-122：正文/AI 产物读取单点——selectArticleBody（真值源 bodyById）。
     body 是快照对象（记录写入即换引用），nonce 依赖在 selector 内部建立。
     【为何必须包 useShallow】selectArticleBody 每次调用都经 bodyViewFrom(rec)
     返回**新对象**，zustand v5 把 selector 直接交给 useSyncExternalStore 且不做
     快照缓存 → React 每次 getSnapshot 都拿到新引用，判定为「未缓存」并反复重渲染
    （console.error "The result of getSnapshot should be cached..." → React #185
     Maximum update depth exceeded，打开文章即崩）。useShallow 逐字段浅比较，
     字段值不变即命中缓存引用，只有记录真变才触发渲染。同 Sidebar.tsx 的既有约定：
     返回新引用的派生 selector 必须包 useShallow。 */
  const body = useAppStore(useShallow((s) => selectArticleBody(s, s.activeArticleId)));
  const { locallyMissingBody, action: fulltextAction } = selectReaderFulltextAction(body, { dataMode, showFulltext, libraryRestoreBusy });
  const hasOriginalUrl = isHttpUrl(art?.url);
  /* 文章之间切换、以及原文↔译文视图切换时，正文淡入一次（REQ-005） */
  const readerViewRef = useRef<HTMLDivElement>(null);
  useEnteringClass(readerViewRef, `${art?.id ?? ''}|${isShowingTranslatedProse}`, styles['reader-entering']);
  /* 正文图片代理（防盗链）：对少数派等白名单式防盗链域名，走后端 fetch_image
     由 ReaderProse 按可见图片节点获取共享租约；正文缓存仍保留原 URL。 */
  const baseHtml = showFulltext || !body.rawContent ? body.content : body.rawContent;
  /* 正文两路呈现（审计 F14 / OPT-012）：源码态展示的是**原始文本**（当前用户选择的
     RSS 原文/提取全文/已消毒译文，未经图片代理——显示代理 base64 会冒充源码），
     渲染态按节点获取图片资源，不重写正文缓存。流式未消毒译文两路都是纯文本。
     Note: 为何源码不能继续走 dangerouslySetInnerHTML、分离契约与取舍 —— 见
     .agents/decisions.md */
  const renderHtml = isShowingTranslatedProse
    ? body.translatedContent
    : baseHtml;
  const sourceText = isShowingTranslatedProse ? body.translatedContent : baseHtml;
  const feedName = useAppStore((s) => (s.activeArticleId ? (s.sourceIndex.get(s.entries.find((a) => a.id === s.activeArticleId)?.feedId ?? '') ?? s.feedIndex.get(s.entries.find((a) => a.id === s.activeArticleId)?.feedId ?? ''))?.feed.name ?? '' : ''));
  const config = useAppStore(
    useShallow((s) => selectFeedConfig(s, art?.feedId ?? '')),
  );
  /* 内联错误：摘要/翻译失败按文章记录（空串 = 无错误） */
  const summaryError = useAppStore((s) => (art ? s.summaryErrors[art.id] || '' : ''));
  const translateError = useAppStore((s) => (art ? s.translateErrors[art.id] || '' : ''));
  /* 摘要卡显隐：默认跟随源/分类的自动摘要开关（未开启则不显示卡片）；
     手动点击「摘要」按钮覆写——点开即展开并生成，再点收起。
     失败后卡片保持展开（展示错误 + 重试按钮）。 */
  const [summaryOverride, setSummaryOverride] = useState<boolean | null>(null);
  const summaryOpen = summaryOverride ?? (config.autoSummary || summaryGenerating || !!summaryError);

  /* 阅读时间估算（中文 ~400字/分钟，英文 ~220词/分钟）。
     P2-5：正文未水合时按它算出来恒为「1 分钟阅读」，水合后又会跳到真实值
     （假数字 + 跳变）。未水合就不显示——宁可暂时没有这一项，也不显示一个
     确定错的数字。TASK-122：正文从 bodyById 读。 */
  const readTime = body.content
    ? `${Math.max(1, Math.round(body.content.replace(/<[^>]+>/g, '').length / 400))} 分钟阅读`
    : '';

  /* ---------- 滚动行为 ---------- */
  const scrollRef = useRef<HTMLDivElement>(null);

  /* 切换文章 → 滚动归零（否则上一篇的滚动深度带到下一篇）；手动摘要覆写态不跨文章保留 */
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
    setSummaryOverride(null);
  }, [art?.id]);

  /* OPT-008B R3：正文修订失效的 Reader 自愈——条目引用的 contents 已更新时
     bodyCache.invalidateContentRevision 把记录清空回 cleared。重水合不能依赖
     Timeline 卡片的 useLazyHydrate（虚拟化会把卡片移出挂载窗；卡片不在树上就
     没有任何人入队，打开中的文章会停在空正文直到用户点击/滚动）。这里对
     activeArticleId 的「cleared 且正文空」观察调幂等 ensureArticleContent：
     loading 态不再满足条件（不重复 IPC），在途旧详情响应由记录 stamp 丢弃，
     新修订的响应落地后重新渲染。AI 清理型 cleared（正文保留）不受影响。 */
  const activeArticleKey = art?.id;
  useEffect(() => {
    if (!activeArticleKey) return;
    if (body.state !== 'unrequested' && (body.state !== 'cleared' || body.content !== '')) return;
    useAppStore.getState().ensureArticleContent(activeArticleKey);
    // Note: exhaustive-deps — 只随「目标文章 × 失效条件」执行；body 快照其余字段
    // 变化（AI 增量等）不该重复触发（重复入队由记录状态守卫兜底）。
  }, [activeArticleKey, body.state, body.content]);
  /* 可见目标的输入变化才惰性只读验签：正文/提取/配置改变立即停止沿用旧 complete。
     校验不会触发生成；相同输入的 Reader/卡片共用在途与缓存。 */
  useEffect(() => {
    if (!art) return;
    useAppStore.getState().ensureAiStatus(art.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [art?.id, aiStatusInput]);

  useReaderAutomaticAi(art?.id, readerViewRef);

  /* 滚动到正文底部 → 标已读（markReadOnScrollBottom，实施方案 §3 已读行为②） */
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || !art || !settings.markReadOnScrollBottom) return;
    const articleId = art.id;
    const onScroll = () => {
      if (el.scrollTop + el.clientHeight >= el.scrollHeight - 24) {
        if (useAppStore.getState().activeArticleId === articleId) {
          useAppStore.getState().markEntriesReadBulk([articleId]);
        }
      }
    };
    el.addEventListener('scroll', onScroll, { passive: true });
    return () => el.removeEventListener('scroll', onScroll);
    // Note: exhaustive-deps — 依赖被有意收窄（只随目标变化执行一次），
    // 补全依赖会导致该副作用在无关状态变化时重复触发，故保留并显式标注。
  }, [art, settings.markReadOnScrollBottom, isRawRenderMode, isShowingTranslatedProse]);

  /* 正文点击代理：<a> 走外链（external.ts）；<img> 走灯箱放大；
     视频/音频原生控件点击不拦截 */
  const handleProseClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement;
    if (target.tagName === 'IMG') {
      const source = originalProseImage(target as HTMLImageElement);
      if (source) {
        e.preventDefault();
        openLightbox(source.url, undefined, source.pageUrl ?? art?.url);
      }
      return;
    }
    handleArticleLinkClick(e);
  };

  return (
    <main className={styles['reader-col']} id="readerContainerCol" data-reader-col="true">
      {!art && (
        <div className={styles['reader-empty-state']}>
          <div style={{ fontSize: 32, marginBottom: 12 }}>📖</div>
          <h4 className={styles['reader-empty-title']}>未选择文章</h4>
          <p className={styles['reader-empty-desc']}>
            在左侧选择一篇文章开始阅读。
          </p>
        </div>
      )}

      {art && (
        <div className={`${styles['reader-active-view']} ${styles['visible']}`} ref={readerViewRef}>
          {/* 顶栏（不随正文滚动）：文章状态操作——标为已读/收藏/源网页/播放 */}
          <div className={styles['reader-topbar']}>
            <button className={ctrl['toggle-action-btn']} onClick={toggleCurrentReadStatus} title={art.isRead ? '标为未读' : '标为已读'}>
              {art.isRead ? <Icons.unreadDot /> : <Icons.check />}
              <span>{art.isRead ? '标为未读' : '标为已读'}</span>
            </button>
            <button className={ctrl['toggle-action-btn']} onClick={toggleCurrentStar} title={art.isStarred ? '取消收藏' : '收藏'}>
              {art.isStarred ? <Icons.starFilled /> : <Icons.star />}
              <span>{art.isStarred ? '取消收藏' : '收藏'}</span>
            </button>
            <button
              className={ctrl['toggle-action-btn']}
              disabled={!hasOriginalUrl}
              onClick={() => {
                if (!art.url) { showToast('该条目没有原文链接'); return; }
                void openExternalWithFeedback(art.url);
              }}
              title="在浏览器中查看原文"
            >
              <Icons.externalLink />
              <span>查看原文</span>
            </button>
            {art.enclosureUrl && (
              <button
                className={`${ctrl['toggle-action-btn']} ${player.audioUrl === art.enclosureUrl ? ctrl['active-accent'] : ''}`}
                onClick={() => {
                  /* 播客/音频附件：阅读视图内直接进 PlayerBar（与播客卡片同一播放器） */
                  playPodcastEpisode(art.title, feedName, art.imageUrl ?? '', art.enclosureUrl ?? '', art.id);
                }}
                title={art.enclosureUrl}
              >
                <Icons.play />
                <span>播放</span>
              </button>
            )}
          </div>

          <div className={styles['reader-scroll-content']} data-reader-scroll="true" ref={scrollRef} style={{ maxWidth: settings.maxWidth }} data-ctx="reader">
            <span className={styles['reader-feed-badge']}>{feedName}</span>
            <h1 className={styles['reader-article-title']}>{art.title}</h1>

              <div className={styles['reader-byline']}>
                {/* TASK-100：署名中文化（此前 `By {author}` 中英混杂，其余 UI 全中文） */}
                {art.author && <span>作者：{art.author}</span>}
              {art.author && <span>·</span>}
              <span className={styles['reader-meta-time']}>{formatRelativeTime(art.publishedAt)}</span>
              {art.tags.length > 0 && (
                <>
                  <span>·</span>
                  <span>{art.tags.join(' / ')}</span>
                </>
              )}
              {settings.showReadTime && readTime && (
                <>
                  <span>·</span>
                  <span className={styles['reader-meta-read-time']}>{readTime}</span>
                </>
              )}
            </div>

            {/* 阅读功能工具栏（标题与正文之间）：摘要/翻译/全文/渲染 */}
            <div className={styles['reader-actions-toolbar']}>
              <div className={styles['reader-actions-left']}>
                <button
                  className={`${ctrl['toggle-action-btn']} ${summaryOpen ? ctrl['active-accent'] : ''}`}
                  onClick={() => {
                    /* 未开自动摘要的源：点开即展开卡片并触发生成（有缓存直接展示）；再点收起 */
                    if (!summaryOpen) triggerReaderSummary();
                    setSummaryOverride(!summaryOpen);
                  }}
                >
                  <Icons.spark />
                  <span>摘要</span>
                </button>
                <button className={ctrl['toggle-action-btn']} onClick={() => toggleReaderTranslation()}>
                  <Icons.globe />
                  <span>{isShowingTranslatedProse ? '显示原文' : '翻译'}</span>
                </button>
                {/* OPT-013 B3：译文产物五态入口——
                    stale（签名不匹配/缺失，含 B1 的旧无签名产物）：「已过期」+
                    重新生成（入口真实调用后端：校验未命中即重新生成）；
                    partial（当前签名 0 < completed < total）：「部分完成（N/M 段）」+
                    继续（复用已完成片段只发缺失段）+ 清除（删后端全签名片段与整篇产物）。
                    生成中/失败态沿用既有流式与错误行呈现；完整态无标记。 */}
                {translationState === 'stale' ? (
                  <>
                    <span className={ctrl['ai-unverified-tag']} title="该译文与当前模型/提示词/正文不匹配（或没有缓存签名）——仍可显示，重新生成即更新为已验证版本">
                      已过期
                    </span>
                    <button className={ctrl['ai-retry-btn']} onClick={() => toggleReaderTranslation({ force: true })}>
                      重新生成
                    </button>
                  </>
                ) : null}
                {translationState === 'partial' && translationSegments ? (
                  <>
                    <span className={ctrl['ai-partial-hint']}>
                      部分完成（已完成 {translationSegments.completed}/{translationSegments.total} 段）
                    </span>
                    <button className={ctrl['ai-retry-btn']} onClick={() => toggleReaderTranslation({ force: true })}>
                      继续
                    </button>
                    <button
                      className={ctrl['ai-retry-btn']}
                      title="删除本机保存的全部分段进度与整篇译文，之后重新生成从零开始"
                      onClick={() => void clearAiProduct(art.id, 'translation')}
                    >
                      清除
                    </button>
                  </>
                ) : null}
                {fulltextAction && (
                  <button
                    className={`${ctrl['toggle-action-btn']} ${showFulltext ? ctrl['active-accent'] : ''}`}
                    disabled={fulltextAction.disabled}
                    onClick={toggleReaderFulltext}
                    title={
                      !body.fulltextExtracted
                        ? '从原文网页提取全文（Readability）'
                        : showFulltext
                          ? '切换到 RSS 原文'
                          : '切换到已提取的全文'
                    }
                  >
                    <Icons.doc />
                    <span>{fulltextAction.label}</span>
                  </button>
                )}
                <button className={ctrl['toggle-action-btn']} onClick={toggleReaderRenderMode} title={isRawRenderMode ? '切换到 HTML 渲染' : '查看原始 HTML 源码'}>
                  {isRawRenderMode ? <Icons.doc /> : <Icons.code />}
                  <span>{isRawRenderMode ? '渲染' : '源码'}</span>
                </button>
              </div>
            </div>

            {/* AI 摘要卡片 */}
            <div className={`${styles['ai-reader-box']} ${summaryOpen ? styles['open'] : ''}`}>
              <div className={styles['ai-box-head']}>
                <div className={styles['ai-badge-label']}>
                  <Icons.spark />
                  <span>摘要</span>
                </div>
                {/* OPT-013 B3：摘要产物 stale（签名不匹配/缺失）→「已过期」+
                    重新生成入口（triggerReaderSummary 走后端校验，未命中即重生成）。 */}
                {summaryState === 'stale' ? (
                  <>
                    <span className={ctrl['ai-unverified-tag']} title="该摘要与当前模型/提示词/正文不匹配（或没有缓存签名）——仍可显示，重新生成即更新为已验证版本">
                      已过期
                    </span>
                    <button className={ctrl['ai-retry-btn']} onClick={() => triggerReaderSummary()}>
                      重新生成
                    </button>
                  </>
                ) : null}
              </div>
              <div className={styles['ai-body-content']}>
                {summaryGenerating ? (
                  /* TASK-100：生成中文案统一「正在生成摘要…」（与通知卡一致） */
                  <span className={ctrl['ai-generating-hint']}>正在生成摘要…</span>
                ) : summaryError ? (
                  <div className={ctrl['ai-error-row']}>
                    <span className={ctrl['ai-error-text']} title={summaryError}>摘要生成失败：{summaryError}</span>
                    <button className={ctrl['ai-retry-btn']} onClick={() => triggerReaderSummary()}>重试</button>
                  </div>
                ) : body.state === 'cleared' && !body.aiSummary ? (
                  /* TASK-122：AI 缓存已被清理（cleared 判别态）——呈现「已清空」而非
                     与「从未生成过」混同的空白（'' vs cleared 语义区分） */
                  <span className={ctrl['ai-generating-hint']}>AI 缓存已清空，可重新生成</span>
                ) : (
                  <p>{body.aiSummary}</p>
                )}
              </div>
            </div>

            {/* 翻译失败内联提示（正文上方，切换按钮旁） */}
            {translateError && !isShowingTranslatedProse && !translating && (
              <div className={`${ctrl['ai-error-row']} ${styles['reader-translate-error']}`}>
                <span className={ctrl['ai-error-text']} title={translateError}>翻译失败：{translateError}</span>
                <button className={ctrl['ai-retry-btn']} onClick={() => toggleReaderTranslation({ force: true })}>重试</button>
              </div>
            )}

            {body.fulltextError && (
              <div className={ctrl['ai-error-row']} role="status">
                <span className={ctrl['ai-error-text']}>{body.fulltextError}</span>
                {!locallyMissingBody && <button className={ctrl['ai-retry-btn']}
                  disabled={body.extractingFulltext || libraryRestoreBusy} onClick={extractCurrentArticle}>重试</button>}
              </div>
            )}

            {/* 正文：源码/渲染/流式三条路径收口在 ReaderProse（F14/OPT-012）。
                传参含义：renderHtml 走净化渲染态（图片节点由租约管理），sourceText 走源码态
                （原始文本，不经代理），isStreamingTranslation 走纯文本。 */}
            {!isShowingTranslatedProse
              && (body.state === 'loading' || body.state === 'failed' || body.state === 'missing' || body.state === 'unrequested') ? (
              /* 正文三态（审计卡2-2，与 SocialCard 同构、对照 t114-x1b 回归）：
                 水合在途/失败/缺失此前直传 ReaderProse（正文整块空白，与卡片
                 的三态呈现不一致）。failed=内联重试（retryHydration 删记录
                 重入队）；missing=缺行文案；loading/未请求=加载占位。译文视图
                 不走本分支（切译文前正文已 ready；译文为空时由 ReaderProse
                按既有契约呈现。
                  Note: 为何在调用点分支、译文与空正文的边界 — 见
                  .agents/decisions.md */
              body.state === 'failed' ? (
                <HydrateFailure
                  message={body.message}
                  onRetry={() => useAppStore.getState().retryHydration(art.id)}
                />
              ) : body.state === 'missing' ? (
                <span className={ctrl['hydrate-placeholder']}>{body.message}</span>
              ) : (
                <span className={ctrl['hydrate-placeholder']}>加载正文…</span>
              )
            ) : !isShowingTranslatedProse && locallyMissingBody ? (
              <div className={ctrl['hydrate-failure']} role="group" aria-label="本机未保存正文" aria-busy={body.extractingFulltext}>
                <span className={ctrl['hydrate-placeholder']}>本机未保存正文</span>
                {hasOriginalUrl && dataMode === 'tauri' ? (
                  <button type="button" className={ctrl['hydrate-retry']}
                    disabled={body.extractingFulltext || libraryRestoreBusy} onClick={extractCurrentArticle}>
                    {body.extractingFulltext ? '正在获取…' : '从原网页重新获取'}
                  </button>
                ) : (
                  <span className={ctrl['hydrate-placeholder']}>没有可用的原文链接，无法重新获取</span>
                )}
              </div>
            ) : (
              <ReaderProse
                renderHtml={renderHtml}
                sourceText={sourceText}
                isSourceMode={isRawRenderMode}
                isStreamingTranslation={isShowingTranslatedProse && !!rawStream}
                style={{
                  fontFamily: settings.fontFamily,
                  fontSize: settings.fontSize,
                  lineHeight: settings.lineHeight / 100,
                }}
                imagePageUrl={art.url}
                imageOwner={`${libraryGeneration}:${art.id}:${body.contentRevision}`}
                imagesEnabled={!libraryRestoreBusy}
                onClick={handleProseClick}
              />
            )}
          </div>
        </div>
      )}
    </main>
  );
}




