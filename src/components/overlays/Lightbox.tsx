import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useAppStore } from '../../store';
import { isTauri } from '../../lib/api';
import { galleryMediaKey } from '../../lib/galleryMedia';
import { needsImageProxy } from '../../lib/imageProxy';
import { Icons } from '../icons';
import { CoverImage } from '../CoverImage';
import { useFocusTrap } from '../useFocusTrap';
import { useImageResource } from '../useImageResource';
import { OVERLAY_LAYER, registerOverlay } from '../../ui';
import styles from '../Overlays.module.css';

export function Lightbox() {
  const lightboxUrl = useAppStore((s) => s.lightboxUrl);
  const lightboxEntryId = useAppStore((s) => s.lightboxEntryId);
  const lightboxPageUrl = useAppStore((s) => s.lightboxPageUrl);
  const gallery = useAppStore((s) => s.lightboxGallery);
  const activeArticleId = useAppStore((s) => s.activeArticleId);
  const currentMediaKey = useAppStore((s) => {
    const item = s.entries.find((entry) => entry.id === s.lightboxGallery?.entryId);
    return item && !item.unavailable ? galleryMediaKey(item) : null;
  });
  const closeLightbox = useAppStore((s) => s.closeLightbox);
  const refreshGalleryLightbox = useAppStore((s) => s.refreshGalleryLightbox);
  const stepGalleryLightbox = useAppStore((s) => s.stepGalleryLightbox);
  const overlayRef = useRef<HTMLDivElement>(null);
  const focusedNodeRef = useRef<HTMLElement | null>(null);
  const sourceKey = gallery?.sourceKey;
  const pendingEntryId = gallery && !gallery.opened ? gallery.entryId : null;

  useEffect(() => {
    if (pendingEntryId && activeArticleId !== pendingEntryId) closeLightbox();
    else if (sourceKey && sourceKey !== currentMediaKey) refreshGalleryLightbox();
  }, [sourceKey, currentMediaKey, pendingEntryId, activeArticleId, closeLightbox, refreshGalleryLightbox]);

  useEffect(() => {
    if (!lightboxUrl) return undefined;
    return registerOverlay(() => closeLightbox(), OVERLAY_LAYER.LIGHTBOX);
  }, [lightboxUrl, closeLightbox]);

  const { onTrapKeyDown } = useFocusTrap(!!lightboxUrl, overlayRef);
  const current = !!gallery && sourceKey === currentMediaKey;
  const imageUrl =
    current && gallery.status === 'ready'
      ? gallery.urls[gallery.index]
      : current && gallery.status === 'loading'
        ? gallery.firstImageUrl
        : null;
  const canStep = current && gallery.status === 'ready' && gallery.urls.length > 1;

  useLayoutEffect(() => {
    if (!lightboxUrl) {
      focusedNodeRef.current = null;
      return;
    }
    const panel = overlayRef.current;
    const previous = focusedNodeRef.current;
    if (!panel || !previous) return;
    const unavailable = !panel.contains(previous);
    const active = document.activeElement;
    if (unavailable && (active === document.body || active === previous || active === null)) {
      (panel.querySelector<HTMLElement>('button:not([disabled])') ?? panel).focus({ preventScroll: true });
    }
  }, [lightboxUrl, canStep, gallery?.status, currentMediaKey]);

  if (!lightboxUrl) return null;

  return createPortal(
    <div
      ref={overlayRef}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-label="图片预览"
      data-overlay-open="true"
      className={styles['lightbox-overlay']}
      onClick={closeLightbox}
      onFocusCapture={(e) => {
        focusedNodeRef.current = e.target;
      }}
      onBlurCapture={(e) => {
        if (
          e.relatedTarget instanceof Node &&
          e.relatedTarget !== document.body &&
          !e.currentTarget.contains(e.relatedTarget)
        ) {
          focusedNodeRef.current = null;
        }
      }}
      onKeyDown={(e) => {
        onTrapKeyDown(e);
        if (
          !lightboxUrl ||
          e.nativeEvent.isComposing ||
          e.nativeEvent.keyCode === 229 ||
          e.ctrlKey ||
          e.metaKey ||
          e.altKey ||
          e.shiftKey
        ) {
          return;
        }
        if (gallery && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
          e.preventDefault();
          e.stopPropagation();
          if (canStep) stepGalleryLightbox(e.key === 'ArrowLeft' ? -1 : 1);
        }
      }}
    >
      {!gallery && (
        <CoverImage
          src={lightboxUrl}
          articleId={lightboxEntryId}
          pageUrl={lightboxPageUrl}
          className={styles['lightbox-img']}
          alt="preview"
        />
      )}
      {gallery && (
        <>
          <button
            className={`${styles['lightbox-control']} ${styles['lightbox-close']}`}
            aria-label="关闭图片预览"
            title="关闭（Esc）"
            onClick={(e) => {
              e.stopPropagation();
              closeLightbox();
            }}
          >
            <Icons.x />
          </button>
          <div className={styles['lightbox-gallery']} onClick={(e) => e.stopPropagation()}>
            {imageUrl && (
              <GalleryPreviewImage
                key={`${gallery.entryId}:${gallery.mediaRevision}:${imageUrl}:${gallery.pageUrl}`}
                src={imageUrl}
                pageUrl={gallery.pageUrl}
                index={gallery.index}
              />
            )}
            {(!current || gallery.status === 'loading') && (
              <div className={styles['lightbox-status']} role="status">加载图片列表…</div>
            )}
            {current && (gallery.status === 'error' || gallery.status === 'empty') && (
              <div className={styles['lightbox-status']} role="status">
                <span>{gallery.status === 'error' ? '图片列表加载失败' : '暂无图片'}</span>
                <button
                  className={styles['lightbox-control']}
                  onClick={(e) => {
                    e.currentTarget.closest<HTMLElement>('[role="dialog"]')?.focus({ preventScroll: true });
                    refreshGalleryLightbox();
                  }}
                >
                  重新加载
                </button>
              </div>
            )}
            <div className={styles['lightbox-navigation']}>
              <button
                className={`${styles['lightbox-control']} ${styles['lightbox-previous']}`}
                aria-label="上一张图片"
                aria-keyshortcuts="ArrowLeft"
                aria-disabled={!canStep}
                onClick={() => {
                  if (canStep) stepGalleryLightbox(-1);
                }}
              >
                <Icons.chevronDown />
              </button>
              <span className={styles['lightbox-position']} role="status" aria-live="polite" aria-atomic="true">
                {current && gallery.status === 'ready' ? `${gallery.index + 1} / ${gallery.urls.length}` : '—'}
              </span>
              <button
                className={`${styles['lightbox-control']} ${styles['lightbox-next']}`}
                aria-label="下一张图片"
                aria-keyshortcuts="ArrowRight"
                aria-disabled={!canStep}
                onClick={() => {
                  if (canStep) stepGalleryLightbox(1);
                }}
              >
                <Icons.chevronDown />
              </button>
            </div>
          </div>
        </>
      )}
    </div>,
    document.body,
  );
}

function GalleryPreviewImage({ src, pageUrl, index }: { src: string; pageUrl?: string; index: number }) {
  const generation = useAppStore((s) => s.libraryGeneration);
  const busy = useAppStore((s) => s.libraryRestoreBusy);
  const { lease, snapshot, retry } = useImageResource(src, pageUrl, !busy, 0, String(generation));
  const [loadedSrc, setLoadedSrc] = useState<string | null>(null);
  const direct = !isTauri() || !needsImageProxy(src);
  const resolved = snapshot.status === 'ready' ? snapshot.src : direct ? src : null;
  const failed = snapshot.status === 'failed';
  const loaded = resolved !== null && loadedSrc === resolved;
  return (
    <div className={styles['lightbox-gallery-image']} aria-busy={!failed && !loaded}>
      {!failed && resolved && (
        <img
          className={styles['lightbox-img']}
          src={resolved}
          referrerPolicy="no-referrer"
          alt={`第 ${index + 1} 张图片`}
          onLoad={() => setLoadedSrc(resolved)}
          onError={() => lease?.failDecode()}
        />
      )}
      {failed ? (
        <div className={styles['lightbox-status']} role="status">
          <span>{snapshot.reason === 'too-large' ? '图片过大，无法加载' : '图片加载失败'}</span>
          <button
            className={styles['lightbox-control']}
            onClick={(event) => {
              event.currentTarget.closest<HTMLElement>('[role="dialog"]')?.focus({ preventScroll: true });
              setLoadedSrc(null);
              retry();
            }}
          >
            重试图片
          </button>
        </div>
      ) : (
        !loaded && <span className={styles['lightbox-image-loading']} role="status">图片加载中…</span>
      )}
    </div>
  );
}
