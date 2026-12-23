<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { t } from "svelte-i18n";

  const AUTOPLAY_KEY = "filemgra.mediaAutoplay";
  const LOOP_KEY = "filemgra.mediaLoop";

  function readPref(key: string): boolean | null {
    try {
      const raw = localStorage.getItem(key);
      if (raw === "true") return true;
      if (raw === "false") return false;
    } catch {
      // ignore storage errors
    }
    return null;
  }

  function writePref(key: string, value: boolean) {
    try {
      localStorage.setItem(key, value ? "true" : "false");
    } catch {
      // ignore storage errors
    }
  }

  let {
    kind,
    src,
    name,
    path,
    defaultAutoplay = false,
    compact = false,
  }: {
    kind: "video" | "audio";
    src: string;
    name: string;
    path: string;
    defaultAutoplay?: boolean;
    compact?: boolean;
  } = $props();

  let autoplayPref = $state<boolean | null>(readPref(AUTOPLAY_KEY));
  let loop = $state(readPref(LOOP_KEY) ?? false);
  const autoplay = $derived(autoplayPref ?? defaultAutoplay);
  let audioEl = $state<HTMLAudioElement | null>(null);
  let videoEl = $state<HTMLVideoElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  // 若 asset 協定未回 CORS 標頭，改以一般模式播放，音波改用後備動畫
  let corsFailed = $state(false);
  // 媒體無法解碼（例如 Linux 缺 GStreamer codec）時顯示提示，不要只留空白播放器
  let mediaError = $state(false);
  // 繪圖用的播放狀態不放進 $state，避免讓重置用的 effect 追蹤到而反覆重置
  let playing = false;

  let audioCtx: AudioContext | null = null;
  let analyser: AnalyserNode | null = null;
  let sourceNode: MediaElementAudioSourceNode | null = null;
  let connectedEl: HTMLAudioElement | null = null;
  let rafId = 0;

  function setAutoplay(next: boolean) {
    autoplayPref = next;
    writePref(AUTOPLAY_KEY, next);
  }

  function setLoop(next: boolean) {
    loop = next;
    writePref(LOOP_KEY, next);
  }

  async function ensureAudioGraph(el: HTMLAudioElement) {
    if (corsFailed) return;
    if (connectedEl === el && analyser) {
      if (audioCtx?.state === "suspended") {
        await audioCtx.resume().catch(() => {});
      }
      return;
    }
    try {
      if (!audioCtx) {
        const Ctx =
          window.AudioContext ||
          (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
        if (!Ctx) return;
        audioCtx = new Ctx();
      }
      if (audioCtx.state !== "running") {
        await audioCtx.resume().catch(() => {});
      }
      // 尚未取得播放權限時不接入，否則聲音會被導進暫停中的 AudioContext 而變成靜音
      if (audioCtx.state !== "running") return;
      if (el !== audioEl) return;
      sourceNode?.disconnect();
      analyser?.disconnect();
      sourceNode = audioCtx.createMediaElementSource(el);
      analyser = audioCtx.createAnalyser();
      analyser.fftSize = 128;
      analyser.smoothingTimeConstant = 0.82;
      sourceNode.connect(analyser);
      analyser.connect(audioCtx.destination);
      connectedEl = el;
    } catch {
      // 若 WebView 限制跨來源或重複連接，仍維持正常播放（音波使用後備動畫）
    }
  }

  function drawVisualizer() {
    const canvas = canvasEl;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const cssWidth = canvas.clientWidth || 320;
    const cssHeight = canvas.clientHeight || 120;
    const targetW = Math.round(cssWidth * dpr);
    const targetH = Math.round(cssHeight * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssWidth, cssHeight);

    const accent =
      getComputedStyle(canvas).getPropertyValue("--accent").trim() || "#4f8cff";
    const barCount = Math.max(20, Math.min(48, Math.floor(cssWidth / 8)));
    const gap = 3;
    const barWidth = Math.max(2, (cssWidth - gap * (barCount - 1)) / barCount);
    const centerY = cssHeight / 2;
    const maxHalfH = cssHeight * 0.42;

    let bins: Uint8Array<ArrayBuffer> | null = null;
    if (analyser && playing && connectedEl === audioEl) {
      bins = new Uint8Array(new ArrayBuffer(analyser.frequencyBinCount));
      analyser.getByteFrequencyData(bins);
    }

    const now = performance.now() / 1000;
    for (let i = 0; i < barCount; i++) {
      let level = 0.08;
      if (bins && bins.length > 0) {
        const binIndex = Math.min(
          bins.length - 1,
          Math.floor((i / barCount) * (bins.length * 0.75))
        );
        level = Math.max(0.08, bins[binIndex] / 255);
      } else if (playing) {
        // 後備輕量動畫（萬一 Web Audio 無法讀取頻譜）
        level = 0.18 + 0.35 * Math.abs(Math.sin(now * 4 + i * 0.45));
      } else {
        level = 0.07 + 0.03 * Math.sin(i * 0.5);
      }

      const halfH = Math.max(2, level * maxHalfH);
      const x = i * (barWidth + gap);
      ctx.fillStyle = accent;
      ctx.globalAlpha = playing ? 0.35 + level * 0.65 : 0.28;
      ctx.beginPath();
      const radius = Math.min(barWidth / 2, halfH);
      ctx.roundRect(x, centerY - halfH, barWidth, halfH * 2, radius);
      ctx.fill();
    }
    ctx.globalAlpha = 1;

    if (playing) {
      rafId = requestAnimationFrame(drawVisualizer);
    }
  }

  function startLoop() {
    cancelAnimationFrame(rafId);
    rafId = requestAnimationFrame(drawVisualizer);
  }

  function stopLoop() {
    cancelAnimationFrame(rafId);
    rafId = 0;
    drawVisualizer();
  }

  $effect(() => {
    void path;
    void kind;
    const canvas = canvasEl;
    untrack(() => {
      playing = false;
      corsFailed = false;
      mediaError = false;
      cancelAnimationFrame(rafId);
      rafId = 0;
      if (kind === "audio" && canvas) drawVisualizer();
    });
  });

  $effect(() => {
    const el = kind === "video" ? videoEl : audioEl;
    if (!el) return;
    el.loop = loop;
  });

  onDestroy(() => {
    cancelAnimationFrame(rafId);
    sourceNode?.disconnect();
    analyser?.disconnect();
    if (audioCtx && audioCtx.state !== "closed") {
      void audioCtx.close().catch(() => {});
    }
  });
</script>

<div class="media-preview" class:compact>
  {#if kind === "video"}
    <div class="video-stage">
      {#key path}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          bind:this={videoEl}
          {src}
          controls
          {autoplay}
          {loop}
          preload="metadata"
          onerror={() => {
            mediaError = true;
          }}
        ></video>
      {/key}
    </div>
  {:else}
    <div class="audio-stage">
      <div class="audio-visualizer">
        <canvas bind:this={canvasEl} aria-hidden="true"></canvas>
      </div>
      <div class="audio-name" title={name}>{name}</div>
      {#key `${path}|${corsFailed}`}
        <audio
          bind:this={audioEl}
          {src}
          crossorigin={corsFailed ? undefined : "anonymous"}
          controls
          {autoplay}
          {loop}
          preload="metadata"
          onplay={(e) => {
            playing = true;
            void ensureAudioGraph(e.currentTarget as HTMLAudioElement);
            startLoop();
          }}
          onpause={() => {
            playing = false;
            stopLoop();
          }}
          onended={() => {
            playing = false;
            stopLoop();
          }}
          onerror={() => {
            if (!corsFailed) corsFailed = true;
            else mediaError = true;
          }}
        ></audio>
      {/key}
    </div>
  {/if}

  {#if mediaError}
    <div class="media-error" role="alert">
      <div>{$t("dialog.previewMediaError")}</div>
      <div class="media-error-hint">{$t("dialog.previewMediaErrorHint")}</div>
    </div>
  {/if}

  <div class="media-options">
    <label class="media-toggle">
      <input
        type="checkbox"
        checked={autoplay}
        onchange={(e) => setAutoplay((e.currentTarget as HTMLInputElement).checked)}
      />
      <span>{$t("dialog.previewAutoplay")}</span>
    </label>
    <label class="media-toggle">
      <input
        type="checkbox"
        checked={loop}
        onchange={(e) => setLoop((e.currentTarget as HTMLInputElement).checked)}
      />
      <span>{$t("dialog.previewLoop")}</span>
    </label>
  </div>
</div>

<style>
  .media-preview {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .video-stage {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: #000;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .video-stage video {
    width: 100%;
    max-height: 100%;
    object-fit: contain;
    display: block;
  }

  .media-preview:not(.compact) .video-stage {
    max-height: 58vh;
  }

  .media-preview:not(.compact) .video-stage video {
    max-height: 56vh;
  }

  .audio-stage {
    flex: 1;
    min-height: 160px;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    justify-content: center;
    gap: 12px;
    padding: 16px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .audio-visualizer {
    width: 100%;
    height: 110px;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .audio-visualizer canvas {
    width: 100%;
    height: 100%;
    display: block;
  }

  .audio-name {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
    text-align: center;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .audio-stage audio {
    width: 100%;
    height: 36px;
  }

  .media-options {
    display: flex;
    align-items: center;
    gap: 14px;
    flex-wrap: wrap;
    padding: 2px 2px 0;
    flex: none;
  }

  .media-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--text-muted);
    cursor: pointer;
    user-select: none;
  }

  .media-toggle input {
    accent-color: var(--accent);
    margin: 0;
  }
  .media-error {
    padding: 10px 12px;
    border: 1px solid var(--border, #8884);
    border-radius: 8px;
    font-size: 13px;
    line-height: 1.5;
  }
  .media-error-hint {
    opacity: 0.75;
    font-size: 12px;
    word-break: break-all;
  }
</style>
