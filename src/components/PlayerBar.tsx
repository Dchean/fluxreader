import { useEffect, useRef } from 'react';
import { useAppStore } from '../store';
import { api, isTauri } from '../lib/api';
import { formatDuration } from '../lib/format';
import { Icons } from './icons';
import { CoverImage } from './CoverImage';
import { useFocusTrap } from './useFocusTrap';
import { OVERLAY_LAYER, registerOverlay } from '../ui';
import {
  audioFailureKey,
  shouldReportAudioFailure,
  type AudioFailureSnapshot,
} from '../lib/copyPolicy';
import styles from './PlayerBar.module.css';
import ctrl from './controls.module.css';

/* ============================================================
   播客底部播放条 —— Mini Player
   真实播放：单个 <audio> 元素随 isActive 挂载；store 状态 ↔ 元素双向同步。
   续播记忆：进度节流落库 settings(last_playback)；重开同一集从上次位置续播。
   时长显示统一走 lib/format.formatDuration（h:mm:ss）——fix-6（自检 UI-P1-1）：
   此前本地 formatClock 只输出 m:ss，61 分钟以上的剧集在迷你条/全屏条显示
   「61:40」式歧义时间，与播客卡片的 1:01:40 口径分叉。
   ============================================================ */

/** 续播记录 localStorage 键（含 url/title/show/cover/pos/duration/updatedAt） */
const PLAYBACK_KEY = 'last_playback';

function persistPlayback(p: {
  url: string; title: string; show: string; cover: string; positionSec: number; durationSec: number;
}) {
  if (!isTauri() || useAppStore.getState().libraryRestoreBusy) return;
  try {
    localStorage.setItem(PLAYBACK_KEY, JSON.stringify({
      url: p.url, title: p.title, show: p.show, cover: p.cover,
      positionSec: p.positionSec, durationSec: p.durationSec, updatedAt: Date.now(),
    }));
  } catch { /* 存储不可用不影响播放 */ }
}

function clearPlayback() {
  if (!isTauri()) return;
  try {
    localStorage.removeItem(PLAYBACK_KEY);
  } catch { /* ignore */ }
}

function readPlayback(): string | null {
  try {
    return localStorage.getItem(PLAYBACK_KEY);
  } catch {
    return null;
  }
}

export function PlayerBar() {
  const player = useAppStore((s) => s.player);
  const togglePlayerPlay = useAppStore((s) => s.togglePlayerPlay);
  const cyclePlaybackSpeed = useAppStore((s) => s.cyclePlaybackSpeed);
  const closePodcastBar = useAppStore((s) => s.closePodcastBar);
  const syncPlayerProgress = useAppStore((s) => s.syncPlayerProgress);
  const playerEnded = useAppStore((s) => s.playerEnded);
  const seekPlayer = useAppStore((s) => s.seekPlayer);
  const skipPlayer = useAppStore((s) => s.skipPlayer);
  const showToast = useAppStore((s) => s.showToast);
  const playerExpanded = useAppStore((s) => s.playerExpanded);
  const togglePlayerExpanded = useAppStore((s) => s.togglePlayerExpanded);

  const audioRef = useRef<HTMLAudioElement>(null);
  /** 待续播位置（读自 last_playback）：{url,pos}，与当前 audioUrl 命中时 seek 一次 */
  const pendingResumeRef = useRef<{ url: string; pos: number } | null>(null);
  /** 落库节流：记录上次写入的整秒 */
  const lastSaveRef = useRef(-1);
  /** play reject 与 error 事件共用同一失败周期，避免同一次失败弹两条 toast。 */
  const lastAudioFailureRef = useRef<AudioFailureSnapshot>(null);

  const reportAudioFailure = (el: HTMLAudioElement, url: string) => {
    const key = audioFailureKey(url);
    const now = Date.now();
    if (!shouldReportAudioFailure(lastAudioFailureRef.current, key, now)) return;
    lastAudioFailureRef.current = { key, at: now };
    showToast('无法播放音频，请检查网络或音频地址', {
      label: '重试播放',
      key,
      run: () => {
        const s = useAppStore.getState();
        // 失败快照只属于这个元素；换集、关闭重开后不可操作另一次播放。
        if (audioRef.current !== el || !s.player.isActive || s.player.audioUrl !== url) {
          s.showToast('该次播放已结束，请在当前剧集上播放');
          return;
        }
        s.applyMediaAction('play');
      },
    });
  };

  /** 续播 seek：只有元数据就绪（readyState ≥ HAVE_METADATA = 1）后才能安全设
      currentTime。两个触发点共用：① loadedmetadata/durationchange 事件；
      ② 续播记录（异步 IPC）返回时若元数据早已就绪。缺 ② 就是 P2-2 ——
      本地文件/强缓存下 metadata 先于 IPC 到达，onMeta 早就跑完，
      pendingResumeRef 才被填上，这次 seek 永远没人执行（续播静默失效）。 */
  const applyPendingResume = (el: HTMLAudioElement | null, url: string) => {
    const pr = pendingResumeRef.current;
    if (!el || !pr || pr.url !== url || pr.pos <= 0) return;
    if (el.readyState < 1) return;      // 元数据未就绪 → 交给 loadedmetadata
    el.currentTime = pr.pos;
    syncPlayerProgress(pr.pos, el.duration || 0);
    pendingResumeRef.current = null;
  };

  /* 换剧集时读续播记录：命中同 URL 且未播完 → 记录待 seek */
  useEffect(() => {
    if (!player.isActive || !player.audioUrl) return;
    if (!isTauri()) return;
    lastSaveRef.current = -1;
    pendingResumeRef.current = null;
    const raw = readPlayback();
    if (!raw) return;
    try {
      const r = JSON.parse(raw) as { url?: string; positionSec?: number; durationSec?: number };
      const pos = Number(r.positionSec) || 0;
      const dur = Number(r.durationSec) || 0;
      // 命中同一集、有有效位置、且未接近结束（< 时长-5s）→ 续播
      if (r.url === player.audioUrl && pos > 0 && (dur <= 0 || pos < dur - 5)) {
        pendingResumeRef.current = { url: r.url, pos };
        applyPendingResume(audioRef.current, player.audioUrl);
      }
    } catch { /* 坏记录忽略 */ }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player.audioUrl, player.isActive]);

  /* ---------- store → audio：播放/暂停/倍速/seek ---------- */
  useEffect(() => {
    lastAudioFailureRef.current = null;
  }, [player.audioUrl, player.isActive]);

  useEffect(() => {
    const el = audioRef.current;
    if (!el || !player.isActive) return;
    let currentAttempt = true;
    if (player.isPlaying) lastAudioFailureRef.current = null;
    if (player.isPlaying) void el.play().catch(() => {
      const s = useAppStore.getState();
      // pause()/换源/关闭会拒绝旧 play Promise；旧尝试没有资格翻转新目标态。
      if (!currentAttempt || audioRef.current !== el || !s.player.isActive
        || !s.player.isPlaying || s.player.audioUrl !== player.audioUrl) return;
      s.applyMediaAction('pause');
      reportAudioFailure(el, player.audioUrl);
    });
    else el.pause();
    return () => { currentAttempt = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player.isPlaying, player.audioUrl, player.isActive]);

  useEffect(() => {
    if (audioRef.current) audioRef.current.playbackRate = player.speed;
  }, [player.speed, player.audioUrl, player.isActive]);

  /* seek 请求（seekToSec 非 null 时执行一次并清空） */
  useEffect(() => {
    const el = audioRef.current;
    if (!el || player.seekToSec == null) return;
    el.currentTime = player.seekToSec;
    useAppStore.setState((s) => ({ player: { ...s.player, seekToSec: null } }));
  }, [player.seekToSec, player.audioUrl, player.isActive]);

  /* ---------- audio → store：进度/时长/结束 + 续播 seek/落库 ---------- */
  useEffect(() => {
    const el = audioRef.current;
    if (!el || !player.isActive) return;
    const currentElement = () => {
      const p = useAppStore.getState().player;
      return audioRef.current === el && p.isActive && p.audioUrl === player.audioUrl;
    };
    const onMeta = () => {
      if (!currentElement()) return;
      syncPlayerProgress(el.currentTime, el.duration || 0);
      // 续播：元数据就绪后再 seek（此时可安全设 currentTime）
      applyPendingResume(el, player.audioUrl);
    };
    const onPlaying = () => {
      if (!currentElement()) return;
      lastAudioFailureRef.current = null;
    };
    const onTime = () => {
      if (!currentElement()) return;
      syncPlayerProgress(el.currentTime, el.duration || 0);
      // 节流落库（整秒变化才写，避免每帧写）
      const s = Math.floor(el.currentTime);
      if (s !== lastSaveRef.current) {
        lastSaveRef.current = s;
        if (s > 0 && el.duration && el.currentTime < el.duration - 3) {
          persistPlayback({
            url: player.audioUrl, title: player.title, show: player.showName,
            cover: player.cover || '', positionSec: el.currentTime, durationSec: el.duration,
          });
        }
      }
    };
    const onEnd = () => {
      if (!currentElement()) return;
      playerEnded();
      clearPlayback();
    };
    const onError = () => {
      if (!currentElement()) return;
      useAppStore.getState().applyMediaAction('pause');
      reportAudioFailure(el, player.audioUrl);
    };
    el.addEventListener('playing', onPlaying);
    el.addEventListener('timeupdate', onTime);
    el.addEventListener('loadedmetadata', onMeta);
    el.addEventListener('durationchange', onMeta);
    el.addEventListener('ended', onEnd);
    el.addEventListener('error', onError);
    return () => {
      el.removeEventListener('playing', onPlaying);
      el.removeEventListener('timeupdate', onTime);
      el.removeEventListener('loadedmetadata', onMeta);
      el.removeEventListener('durationchange', onMeta);
      el.removeEventListener('ended', onEnd);
      el.removeEventListener('error', onError);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player.audioUrl, player.title, player.showName, player.cover, player.isActive]);

  /* ---------- SMTC 系统媒体控制同步（节流 1s，进度变化才推送） ---------- */
  const lastSentRef = useRef({ pos: -1, playing: null as boolean | null, title: '' });
  useEffect(() => {
    // 播放条关闭 → SMTC 置 Stopped
    if (!player.isActive) return;
    const pos = Math.floor(player.positionSec);
    const metaChanged = player.title !== lastSentRef.current.title;
    const posChanged = pos !== lastSentRef.current.pos;
    const stateChanged = player.isPlaying !== lastSentRef.current.playing;
    if (!metaChanged && !posChanged && !stateChanged) return;
    lastSentRef.current = { pos, playing: player.isPlaying, title: player.title };
    void api.mediaUpdateFull(
      player.title,
      player.showName,
      player.durationSec,
      player.positionSec,
      player.isPlaying,
    ).catch(() => {/* SMTC 失败不影响播放 */ });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player.title, player.showName, player.positionSec, player.isPlaying, player.durationSec, player.isActive]);

  /* 播放条卸载/关闭 → 保存进度 + SMTC 停止 */
  useEffect(() => {
    if (!player.isActive) {
      if (lastSentRef.current.title) {
        // 关闭前把当前进度落库（未播完才存）
        if (player.audioUrl && player.positionSec > 0 && (player.durationSec <= 0 || player.positionSec < player.durationSec - 3)) {
          persistPlayback({
            url: player.audioUrl, title: player.title, show: player.showName,
            cover: player.cover || '', positionSec: player.positionSec, durationSec: player.durationSec,
          });
        }
        lastSentRef.current = { pos: -1, playing: null, title: '' };
        void api.mediaStop().catch(() => {});
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player.isActive]);

  /* 关闭播放条不再卸载整个组件（见下方 return 的常驻挂载）：原先这里
     `if (!player.isActive) return null;` 会让元素立即卸载，消失方向只能硬切。 */

  const pct = player.durationSec > 0 ? Math.min(100, (player.positionSec / player.durationSec) * 100) : 0;

  return (
    <>
      {/* 常驻挂载：可见性交给 .active + display 离散过渡（PlayerBar.module.css REQ-005 段），
          出现与消失两个方向都会过渡。原先 !isActive 时直接 return null，
          元素被立即卸载，只有挂载键帧能播出现方向，消失仍是硬切。 */}
      <div className={`${styles['podcast-bottom-bar']} ${player.isActive ? styles['active'] : ''}`}>
        {/* 单例 audio：仍随 isActive 挂载/卸载（播放生命周期与原先一致），src 变更即换剧集。续播 seek 在 onMeta 做。 */}
        {player.isActive && <audio key={player.audioUrl} ref={audioRef} src={player.audioUrl} preload="metadata" />}

        <div className={styles['player-track-info']}>
          {/* 封面：共享 CoverImage（与卡片/全屏播放器共用同一缓存与上报去重） */}
          <CoverImage src={player.cover} articleId={player.coverEntryId} pageUrl={player.coverPageUrl} enabled={player.isActive} className={styles['player-cover']} alt="cover" />
          <div className={styles['player-titles']}>
            <div className={styles['player-title']}>{player.title}</div>
            <div className={styles['player-subtitle']}>{player.showName}</div>
          </div>
        </div>

        <div className={styles['player-center-controls']}>
          <div className={styles['player-buttons-row']}>
            {/* TASK-100 U4：播放器六控件全部 SVG 化（暂停/播放/关闭/快退/快进/全屏图标来自 Icons），颜色走 currentColor */}
            <button className={`${ctrl['win-btn']} ${ctrl['skip-btn']}`} onClick={() => skipPlayer(-15)} title="后退 15 秒">
              <Icons.rotateCcw />
              <span>15</span>
            </button>
            <button
              className={ctrl['podcast-play-circle']}
              onClick={togglePlayerPlay}
              style={{ width: 32, height: 32, fontSize: 11 }}
              title={player.isPlaying ? '暂停 (Space)' : '播放 (Space)'}
            >
              {player.isPlaying ? <Icons.pause /> : <Icons.play />}
            </button>
            <button className={`${ctrl['win-btn']} ${ctrl['skip-btn']}`} onClick={() => skipPlayer(30)} title="快进 30 秒">
              <span>30</span>
              <Icons.rotateCw />
            </button>
          </div>
          <div className={styles['player-progress-row']}>
            <span className={styles['player-time-tag']}>{formatDuration(player.positionSec)}</span>
            <div
              className={styles['player-progress-track']}
              onClick={(e) => {
                if (player.durationSec <= 0) return;
                const rect = e.currentTarget.getBoundingClientRect();
                const ratio = (e.clientX - rect.left) / rect.width;
                seekPlayer(Math.max(0, Math.min(1, ratio)) * player.durationSec);
              }}
              role="slider"
              aria-label="播放进度"
              aria-valuenow={Math.round(pct)}
              aria-valuemin={0}
              aria-valuemax={100}
              tabIndex={0}
              /* 可聚焦就必须可操作（契约 §1.2 激活等价）：此前只有 onClick，
                 键盘 Tab 到这里后按任何键都无反应。方向键与全屏条同源（±5 秒），
                 Home 回到起点，均走同一个 seekPlayer。 */
              onKeyDown={(e) => {
                if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
                  e.preventDefault();
                  if (player.durationSec <= 0) return;
                  const delta = e.key === 'ArrowRight' ? 5 : -5;
                  seekPlayer(Math.max(0, Math.min(player.durationSec, player.positionSec + delta)));
                } else if (e.key === 'Home') {
                  e.preventDefault();
                  seekPlayer(0);
                }
              }}
            >
              <div className={styles['player-progress-fill']} style={{ width: `${pct}%` }} />
            </div>
            <span className={styles['player-time-tag']}>{formatDuration(player.durationSec)}</span>
          </div>
        </div>

        <div className={styles['player-right-controls']}>
          <button className={ctrl['toggle-action-btn']} onClick={togglePlayerExpanded} title="展开全屏播放器"
            style={{ padding: '2px 8px', fontSize: 11 }}>
            <Icons.maximize />
            <span>展开</span>
          </button>
          <button
            className={ctrl['toggle-action-btn']}
            onClick={cyclePlaybackSpeed}
            style={{ padding: '2px 8px', fontSize: 11 }}
          >
            {player.speed.toFixed(1)}x
          </button>
          <button className={ctrl['win-btn']} onClick={closePodcastBar} title="关闭播放器"><Icons.x /></button>
        </div>
      </div>

      {/* Full Player 大浮层：复用同一 store 播放源（audio 在 Mini 常驻），仅提供更大视图与控制。
          常驻挂载，可见性由 open 类驱动（.player-full-overlay.open 的 display 离散过渡），
          出现/消失双向都过渡；Esc（App.tsx 全局键）、点遮罩、收起按钮的关闭行为不变。 */}
      <PlayerFullOverlay
        open={playerExpanded && player.isActive}
        player={player}
        onPlayPause={togglePlayerPlay}
        onSeek={seekPlayer}
        onSkip={skipPlayer}
        onSpeed={cyclePlaybackSpeed}
        onClose={() => togglePlayerExpanded()}
        onStop={closePodcastBar}
        formatDuration={formatDuration}
      />
    </>
  );
}

/** Full Player 覆盖层：封面/标题/大进度条/控制钮；无独立 audio（复用底部条的音源）。 */
function PlayerFullOverlay({
  open, player, onPlayPause, onSeek, onSkip, onSpeed, onClose, onStop, formatDuration,
}: {
  /** 可见性：true 时挂 .open（display:flex + opacity 1），false 时 display:none（不可聚焦、读屏不可达） */
  open: boolean;
  player: ReturnType<typeof useAppStore.getState>['player'];
  onPlayPause: () => void;
  onSeek: (sec: number) => void;
  onSkip: (d: number) => void;
  onSpeed: () => void;
  onClose: () => void;
  onStop: () => void;
  formatDuration: (sec: number) => string;
}) {
  const pct = player.durationSec > 0 ? Math.min(100, (player.positionSec / player.durationSec) * 100) : 0;
  const seekByRatio = (clientX: number, el: HTMLElement) => {
    if (player.durationSec <= 0) return;
    const rect = el.getBoundingClientRect();
    const ratio = (clientX - rect.left) / rect.width;
    onSeek(Math.max(0, Math.min(1, ratio)) * player.durationSec);
  };
  /* 与 ModalOverlay 同口径（共享 useFocusTrap）：打开时焦点移入面板、Tab/Shift+Tab
     循环限制在播放器卡内、关闭时焦点还原到触发元素（此前有 role=dialog 无焦点
     管理，Tab 会穿透到被覆盖的三栏）。 */
  const fullCardRef = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);
  useEffect(() => {
    if (!open) return undefined;
    return registerOverlay(() => onCloseRef.current(), OVERLAY_LAYER.PLAYER_FULL);
  }, [open]);
  const { onTrapKeyDown } = useFocusTrap(open, fullCardRef);
  return (
    /* 复核 P3-1：role 与 aria-label 必须同元素——读屏把带 role 的外层 overlay
       播报为「无名对话框」；内层 card 只承担焦点陷阱面板（tabIndex=-1）。 */
    <div
      className={`${styles['player-full-overlay']} ${open ? styles['open'] : ''}`}
      data-overlay-open={open ? 'true' : undefined}
      inert={!open || undefined}
      role="dialog"
      aria-modal="true"
      aria-label="全屏播放器"
      onClick={onClose}
    >
      <div
        ref={fullCardRef}
        tabIndex={-1}
        className={styles['player-full-card']}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={onTrapKeyDown}
      >
        <div className={styles['player-full-cover-wrap']}>
          <CoverImage
            src={player.cover}
            articleId={player.coverEntryId}
            pageUrl={player.coverPageUrl}
            enabled={open}
            className={styles['player-full-cover']}
            alt=""
            fallbackClassName={`${styles['player-full-cover']} ${styles['player-full-cover-fallback']} ${ctrl['cover-fallback']}`}
            empty={<div className={`${styles['player-full-cover']} ${styles['player-full-cover-fallback']}`} />}
          />
        </div>
        <div className={styles['player-full-meta']}>
          <div className={styles['player-full-show']}>{player.showName}</div>
          <div className={styles['player-full-title']}>{player.title}</div>
          <div>
            {/* 全屏进度条：此前只能鼠标点击 seek（无 role/tabIndex）。
                这里补齐与迷你条一致的 slider 语义 + 键盘 seek（方向键 ±5 秒），
                键盘动作与鼠标点击同源（都走 onSeek）。 */}
            <div className={`${styles['player-progress-track']} ${styles['player-full-track']}`}
              role="slider"
              tabIndex={0}
              aria-label="播放进度"
              aria-valuenow={Math.round(pct)}
              aria-valuemin={0}
              aria-valuemax={100}
              onKeyDown={(e) => {
                if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
                  e.preventDefault();
                  onSkip(e.key === 'ArrowRight' ? 5 : -5);
                } else if (e.key === 'Home') {
                  e.preventDefault();
                  onSeek(0);
                }
              }}
              onClick={(e) => seekByRatio(e.clientX, e.currentTarget)}>
              <div className={styles['player-progress-fill']} style={{ width: `${pct}%` }} />
            </div>
            <div className={styles['player-full-times']}>
              <span>{formatDuration(player.positionSec)}</span>
              <span>{formatDuration(player.durationSec)}</span>
            </div>
          </div>
          <div className={styles['player-full-controls']}>
            <button className={`${ctrl['win-btn']} ${ctrl['skip-btn']}`} onClick={() => onSkip(-15)} title="后退 15 秒">
              <Icons.rotateCcw />
              <span>15</span>
            </button>
            <button className={`${ctrl['podcast-play-circle']} ${styles['player-full-play']}`} onClick={onPlayPause}
              title={player.isPlaying ? '暂停 (Space)' : '播放 (Space)'}>
              {player.isPlaying ? <Icons.pause /> : <Icons.play />}
            </button>
            <button className={`${ctrl['win-btn']} ${ctrl['skip-btn']}`} onClick={() => onSkip(30)} title="快进 30 秒">
              <span>30</span>
              <Icons.rotateCw />
            </button>
            <button className={ctrl['toggle-action-btn']} onClick={onSpeed} title="倍速">{player.speed.toFixed(1)}x</button>
          </div>
          <div className={styles['player-full-actions']}>
            <button className={ctrl['toggle-action-btn']} onClick={onClose}>收起</button>
            <button className={ctrl['toggle-action-btn']} onClick={onStop}>关闭播放器</button>
          </div>
        </div>
      </div>
    </div>
  );
}

