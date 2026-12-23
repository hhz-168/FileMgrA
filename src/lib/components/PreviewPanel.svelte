<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError, PreviewData } from "$lib/types";
  import { formatSize, isPreviewableEntry } from "$lib/utils";
  import {
    directAudioUrl,
    directImageUrl,
    directVideoUrl,
    docKindForExt,
    docLoadGate,
    isDocKind,
    preloadImage,
  } from "$lib/preview/fileBytes";
  import DocumentPreview from "./DocumentPreview.svelte";
  import Icon from "./Icon.svelte";
  import MediaPreview from "./MediaPreview.svelte";

  const previewEntry = $derived.by(() => {
    if (!app.autoPreview) return null;
    const pane = app.getActivePane();
    const tab = app.getActiveTabByPane(pane);
    if (!pane || !tab || tab.selection.length !== 1) return null;
    const entry = app.getDisplayEntries(tab).find((item) => item.path === tab.selection[0]);
    if (!entry || !isPreviewableEntry(entry)) return null;
    return entry;
  });

  const activePaneId = $derived(app.getActivePane()?.id ?? null);
  const previewPath = $derived(previewEntry?.path ?? null);
  const previewName = $derived(previewEntry?.name ?? "");
  const previewPaneId = $derived(activePaneId);

  // SFTP 遠端可能很慢、本機大型 Office 檔解析較重：先顯示按鈕，按下才載入
  const clickReason = $derived.by((): "remote" | "large" | null => {
    const entry = previewEntry;
    if (!entry) return null;
    const kind = docKindForExt(entry.extension);
    if (kind) return docLoadGate(entry.path, kind, entry.size);
    if (/^sftp:\/\//i.test(entry.path)) return "remote";
    return null;
  });
  // 已由使用者確認載入過的路徑（響應式，切換檔案不會誤放行其他遠端檔案）
  const armedPaths = $state(new Set<string>());
  const previewCache = new Map<string, PreviewData>();
  const PREVIEW_CACHE_MAX = 24;
  // 快取只在切換檔案時查一次（Map 本身不是響應式）；文件類只快取中繼資料
  const waitingForClick = $derived(
    clickReason !== null &&
      previewPath !== null &&
      !armedPaths.has(previewPath) &&
      !previewCache.has(previewPath)
  );

  function armPreview(path: string | null) {
    if (path !== null) armedPaths.add(path);
  }

  function cachePreview(key: string, value: PreviewData) {
    if (previewCache.has(key)) previewCache.delete(key);
    previewCache.set(key, value);
    while (previewCache.size > PREVIEW_CACHE_MAX) {
      const oldest = previewCache.keys().next().value;
      if (oldest === undefined) break;
      previewCache.delete(oldest);
    }
  }

  let dismissedPath = $state<string | null>(null);
  let side = $state<"left" | "right">("right");
  let leftOffset = $state(16);
  let resizeTick = $state(0);
  let data = $state<PreviewData | null>(null);
  let dataPath = $state<string | null>(null);
  let error = $state<AppError | null>(null);
  let errorPath = $state<string | null>(null);
  let spinnerVisible = $state(false);
  let loadSeq = 0;

  // 只採信目前路徑的結果；切換檔案時同步查快取，避免在 effect 執行前先閃一下載入中
  const currentData = $derived.by(() => {
    const path = previewPath;
    if (!path) return null;
    if (data && dataPath === path) return data;
    if (waitingForClick) return null;
    return previewCache.get(path) ?? null;
  });
  const currentError = $derived(error && errorPath === previewPath ? error : null);
  // 切換到下一個檔案時保留上一張已解碼的圖片，等新圖片解碼完成再整張替換，避免空白閃爍。
  // 文件類必須等新資料到手才渲染（避免用舊資料搭配新路徑）。
  const shownData = $derived.by(() => {
    if (currentData) return currentData;
    if (currentError || waitingForClick) return null;
    if (data && (data.kind === "image" || data.kind === "text")) return data;
    return null;
  });

  const previewList = $derived.by(() => {
    const pane = app.getActivePane();
    const tab = app.getActiveTabByPane(pane);
    if (!pane || !tab) return [];
    return app.getDisplayEntries(tab).filter((item) => isPreviewableEntry(item));
  });
  const previewIndex = $derived(
    previewPath ? previewList.findIndex((entry) => entry.path === previewPath) : -1
  );

  function stepPreview(delta: number) {
    if (previewList.length < 2 || previewIndex < 0) return;
    const pane = app.getActivePane();
    const tab = app.getActiveTabByPane(pane);
    if (!pane || !tab) return;
    const next = previewList[(previewIndex + delta + previewList.length) % previewList.length];
    if (next) app.selectEntry(pane.id, tab, next);
  }

  const visible = $derived(
    previewPath !== null && previewPath !== dismissedPath && !app.dragActive
  );

  $effect(() => {
    // 關閉後若切換到其它檔案（或取消選取），要忘掉先前被關閉的路徑，否則之後再選回同一個檔案就不會再開啟預覽
    if (dismissedPath !== null && previewPath !== dismissedPath) dismissedPath = null;
  });

  function computeSide() {
    if (!previewPaneId) return;
    const el = document.querySelector(`[data-pane-id="${previewPaneId}"]`);
    if (!el) return;
    const wrap = el.closest(".pane-grid-wrap");
    const rect = el.getBoundingClientRect();
    const wrapRect = wrap ? wrap.getBoundingClientRect() : { left: 0, width: window.innerWidth };
    const center = rect.left + rect.width / 2;
    const wrapCenter = wrapRect.left + wrapRect.width / 2;
    side = center > wrapCenter + 8 ? "left" : "right";
    // 出現在左側時靠視窗最左邊（相對 pane-grid-wrap 換算偏移）
    leftOffset = 16 - wrapRect.left;
  }

  $effect(() => {
    void previewPaneId;
    void previewPath;
    void app.layout;
    void app.sidebarOpen;
    void app.sidebarWidth;
    void resizeTick;
    computeSide();
  });

  // 只依賴穩定 key（路徑＋大小＋修改時間）：watcher 重載 listing 會換 entry 物件，
  // 若依賴 identity，預覽會跟著一直重整。
  const previewKey = $derived(
    previewEntry
      ? `${previewEntry.path}|${previewEntry.size}|${previewEntry.modified ?? ""}|${previewEntry.extension ?? ""}`
      : null
  );

  $effect(() => {
    void previewKey;
    const path = previewPath;
    const waiting = waitingForClick;
    const entry = untrack(() => previewEntry);
    const mySeq = ++loadSeq;
    error = null;
    errorPath = null;
    spinnerVisible = false;
    if (!path || waiting) return;
    const cached = previewCache.get(path);
    if (cached) {
      previewCache.delete(path);
      previewCache.set(path, cached);
      data = cached;
      dataPath = path;
      return;
    }

    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | null = null;
    const spinnerTimer = setTimeout(() => {
      if (mySeq === loadSeq) spinnerVisible = true;
    }, 140);

    const applyResult = (result: PreviewData) => {
      if (mySeq !== loadSeq || controller.signal.aborted) return;
      clearTimeout(spinnerTimer);
      cachePreview(path, result);
      data = result;
      dataPath = path;
      spinnerVisible = false;
    };

    const loadBackend = () => {
      if (mySeq !== loadSeq || controller.signal.aborted) return;
      api
        .readPreview(path, 900)
        .then(async (result) => {
          if (mySeq !== loadSeq || controller.signal.aborted) return;
          if (result.kind === "image" && result.dataUrl) {
            const ok = await preloadImage(result.dataUrl, controller.signal);
            if (mySeq !== loadSeq || controller.signal.aborted) return;
            if (!ok) throw new Error("image decode failed");
          }
          applyResult(result);
        })
        .catch((err) => {
          if (mySeq !== loadSeq || controller.signal.aborted) return;
          error = toAppError(err);
          errorPath = path;
          spinnerVisible = false;
        });
    };

    // 本機常見影片 / 音樂直接以 asset 協定交由 WebView 串流播放
    const directVideo =
      entry && entry.path === path ? directVideoUrl(path, entry.extension) : null;
    if (directVideo && entry) {
      applyResult({
        kind: "video",
        dataUrl: directVideo,
        size: entry.size,
        truncated: false,
      });
      return () => {
        controller.abort();
        clearTimeout(spinnerTimer);
      };
    }

    const directAudio =
      entry && entry.path === path ? directAudioUrl(path, entry.extension) : null;
    if (directAudio && entry) {
      applyResult({
        kind: "audio",
        dataUrl: directAudio,
        size: entry.size,
        truncated: false,
      });
      return () => {
        controller.abort();
        clearTimeout(spinnerTimer);
      };
    }

    // 本機常見圖片讓 WebView 直接以 asset 協定載入原檔，不需等後端縮圖與 IPC
    const direct = entry && entry.path === path ? directImageUrl(path, entry.extension) : null;
    if (direct && entry) {
      const result: PreviewData = {
        kind: "image",
        dataUrl: direct,
        size: entry.size,
        truncated: false,
      };
      void preloadImage(direct, controller.signal).then((ok) => {
        if (mySeq !== loadSeq || controller.signal.aborted) return;
        if (ok) applyResult(result);
        else loadBackend();
      });
    } else {
      // 其他類型走後端預覽；短延遲合併連續選取，避免快速切換時反覆觸發
      timer = setTimeout(loadBackend, 45);
    }
    return () => {
      controller.abort();
      if (timer) clearTimeout(timer);
      clearTimeout(spinnerTimer);
    };
  });

  function close() {
    if (previewPath !== null) dismissedPath = previewPath;
  }

  let panelEl = $state<HTMLElement | null>(null);

  function startPanelResize(event: PointerEvent, resizeX: boolean, resizeY: boolean) {
    if (event.button !== 0 || !panelEl) return;
    event.preventDefault();
    event.stopPropagation();
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const rect = panelEl.getBoundingClientRect();
    const parentRect = (panelEl.offsetParent as HTMLElement | null)?.getBoundingClientRect();
    const maxWidth = Math.max(260, (parentRect?.width ?? window.innerWidth) - 32);
    const maxHeight = Math.max(200, (parentRect?.height ?? window.innerHeight) - 32);
    const startX = event.clientX;
    const startY = event.clientY;
    // 面板靠右時拖的是左緣，往左拉才是變寬
    const direction = side === "right" ? -1 : 1;
    const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

    const onMove = (ev: PointerEvent) => {
      app.setPreviewPanelSize({
        width: resizeX
          ? clamp(rect.width + direction * (ev.clientX - startX), 260, maxWidth)
          : app.previewPanelSize.width,
        height: resizeY
          ? clamp(rect.height + (ev.clientY - startY), 200, maxHeight)
          : app.previewPanelSize.height,
      });
    };
    const onUp = () => {
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
      handle.removeEventListener("lostpointercapture", onUp);
      document.body.classList.remove("resizing-preview");
    };
    document.body.classList.add("resizing-preview");
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", onUp);
    handle.addEventListener("pointercancel", onUp);
    handle.addEventListener("lostpointercapture", onUp);
  }

  const panelStyle = $derived.by(() => {
    const parts = [`width: ${app.previewPanelSize.width}px`];
    if (app.previewPanelSize.height !== null) {
      parts.push(`height: ${app.previewPanelSize.height}px`, "bottom: auto");
    }
    if (side === "left") parts.push(`left: ${leftOffset}px`);
    return parts.join("; ");
  });

  function handleKeydown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    if (!visible) return;
    if (app.dialog || app.contextMenu || app.editingAddress || app.renaming) return;
    event.preventDefault();
    close();
  }

  onMount(() => {
    const onResize = () => {
      resizeTick += 1;
    };
    window.addEventListener("resize", onResize);
    window.addEventListener("keydown", handleKeydown);
    return () => {
      window.removeEventListener("resize", onResize);
      window.removeEventListener("keydown", handleKeydown);
    };
  });
</script>

{#if visible && previewPath}
  <aside
    class="preview-panel"
    class:left={side === "left"}
    class:right={side === "right"}
    style={panelStyle}
    bind:this={panelEl}
    aria-label={$t("dialog.previewTitle")}
  >
    <div
      class="panel-resize edge-x"
      class:at-left={side === "right"}
      class:at-right={side === "left"}
      role="separator"
      aria-orientation="vertical"
      onpointerdown={(event) => startPanelResize(event, true, false)}
      ondblclick={() => app.resetPreviewPanelSize()}
    ></div>
    <div
      class="panel-resize edge-y"
      role="separator"
      aria-orientation="horizontal"
      onpointerdown={(event) => startPanelResize(event, false, true)}
      ondblclick={() => app.resetPreviewPanelSize()}
    ></div>
    <div
      class="panel-resize corner"
      class:at-left={side === "right"}
      class:at-right={side === "left"}
      role="presentation"
      onpointerdown={(event) => startPanelResize(event, true, true)}
      ondblclick={() => app.resetPreviewPanelSize()}
    ></div>
    <header class="preview-head">
      <span class="preview-icon"><Icon name="eye" size={14} /></span>
      <span class="preview-title" title={previewPath}>{previewName}</span>
      {#if previewList.length > 1}
        <span class="preview-counter" aria-live="polite">
          {previewIndex + 1} / {previewList.length}
        </span>
        <button
          type="button"
          class="icon-btn tiny"
          aria-label={$t("dialog.previewPrevFile")}
          title={$t("dialog.previewPrevFile")}
          onclick={() => stepPreview(-1)}
        >
          <Icon name="chevron-left" size={14} />
        </button>
        <button
          type="button"
          class="icon-btn tiny"
          aria-label={$t("dialog.previewNextFile")}
          title={$t("dialog.previewNextFile")}
          onclick={() => stepPreview(1)}
        >
          <Icon name="chevron-right" size={14} />
        </button>
      {/if}
      <button
        type="button"
        class="icon-btn tiny"
        aria-label={$t("common.close")}
        title={$t("common.close")}
        onpointerdown={(event) => event.stopPropagation()}
        onclick={(event) => {
          event.stopPropagation();
          close();
        }}
      >
        <Icon name="x" size={13} />
      </button>
    </header>
    <div class="preview-body">
      {#if waitingForClick && previewEntry}
        <div class="preview-state column">
          <span>
            {clickReason === "remote" ? $t("dialog.previewRemoteHint") : $t("dialog.previewLargeHint")}
          </span>
          <span class="preview-size">{formatSize(previewEntry.size)}</span>
          <button type="button" class="btn primary" onclick={() => armPreview(previewPath)}>
            <Icon name="eye" size={13} />
            {$t("dialog.previewLoadButton")}
          </button>
        </div>
      {:else if currentError}
        <div class="preview-state error">
          {translateError(currentError, $t)}
        </div>
      {:else if shownData?.kind === "image"}
        <div class="preview-image-wrap">
          <img src={shownData.dataUrl} alt={previewName} draggable="false" />
        </div>
      {:else if (currentData?.kind === "video" || currentData?.kind === "audio") && currentData.dataUrl}
        <MediaPreview
          kind={currentData.kind}
          src={currentData.dataUrl}
          name={previewName}
          path={previewPath}
          compact
        />
      {:else if shownData?.kind === "text"}
        <pre class="preview-text">{shownData.content}</pre>
      {:else if currentData && isDocKind(currentData.kind)}
        <DocumentPreview kind={currentData.kind} path={previewPath} size={currentData.size} />
      {:else if currentData}
        <div class="preview-state">{$t("dialog.previewUnsupported")}</div>
      {:else if spinnerVisible}
        <div class="preview-state">
          <span class="spinner"></span>
          <span>{$t("dialog.previewLoading")}</span>
        </div>
      {:else}
        <div class="preview-state"></div>
      {/if}
    </div>
    <!-- 固定保留頁腳高度，避免切換檔案時內容區高度跳動造成預覽閃爍 -->
    <footer
      class="preview-foot"
      class:placeholder={!currentData || currentData.kind === "none"}
      aria-hidden={!currentData || currentData.kind === "none"}
    >
      {#if currentData && currentData.kind !== "none"}
        {formatSize(currentData.size)}
        {#if currentData.truncated}
          <span>· {$t("dialog.previewTruncated")}</span>
        {/if}
      {/if}
    </footer>
  </aside>
{/if}

<style>
  .preview-panel {
    position: absolute;
    top: 16px;
    bottom: 16px;
    width: 380px;
    max-width: calc(100% - 32px);
    max-height: calc(100% - 32px);
    z-index: 45;
    display: flex;
    flex-direction: column;
    background: var(--bg-panel);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-lg);
    overflow: hidden;
  }

  .preview-panel.left {
    left: 16px;
  }

  .preview-panel.right {
    right: 16px;
  }

  .panel-resize {
    position: absolute;
    z-index: 5;
    touch-action: none;
  }

  .panel-resize.edge-x {
    top: 0;
    bottom: 0;
    width: 6px;
    cursor: ew-resize;
  }

  .panel-resize.edge-y {
    left: 0;
    right: 0;
    bottom: 0;
    height: 6px;
    cursor: ns-resize;
  }

  .panel-resize.corner {
    bottom: 0;
    width: 14px;
    height: 14px;
    z-index: 6;
  }

  .panel-resize.at-left {
    left: 0;
  }

  .panel-resize.at-right {
    right: 0;
  }

  .panel-resize.corner.at-left {
    cursor: nesw-resize;
  }

  .panel-resize.corner.at-right {
    cursor: nwse-resize;
  }

  .panel-resize:hover,
  :global(body.resizing-preview) .panel-resize:active {
    background: color-mix(in srgb, var(--accent) 35%, transparent);
  }

  .preview-head {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 36px;
    padding: 0 6px 0 10px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elevated);
    flex: none;
  }

  .preview-icon {
    display: inline-flex;
    color: var(--accent);
    flex: none;
  }

  .preview-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .preview-counter {
    flex: none;
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .preview-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: auto;
    padding: 10px;
    background: var(--bg-panel);
  }

  .preview-state {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 120px;
    color: var(--text-faint);
    font-size: 12.5px;
    text-align: center;
  }

  .preview-state.error {
    color: var(--danger);
  }

  .preview-state.column {
    flex-direction: column;
    gap: 10px;
  }

  .preview-size {
    font-size: 11.5px;
  }

  .preview-image-wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .preview-image-wrap img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    display: block;
  }

  .preview-text {
    margin: 0;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 10px 12px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    color: var(--text);
  }

  .preview-foot {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 12px;
    border-top: 1px solid var(--border);
    color: var(--text-faint);
    font-size: 11px;
    flex: none;
  }

  .preview-foot.placeholder {
    visibility: hidden;
  }
</style>
