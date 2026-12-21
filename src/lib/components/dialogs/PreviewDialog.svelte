<script lang="ts">
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError, PreviewData } from "$lib/types";
  import { formatSize } from "$lib/utils";
  import {
    directImageUrl,
    directVideoUrl,
    docLoadGate,
    imageExtFromPath,
    isDocKind,
    preloadImage,
  } from "$lib/preview/fileBytes";
  import Icon from "../Icon.svelte";
  import DocumentPreview from "../DocumentPreview.svelte";
  import Modal from "../Modal.svelte";

  let { path, name }: { path: string; name: string } = $props();

  let data = $state<PreviewData | null>(null);
  let dataPath = $state<string | null>(null);
  let error = $state<AppError | null>(null);
  let errorPath = $state<string | null>(null);
  let loading = $state(true);
  let armedPath = $state<string | null>(null);
  let loadSeq = 0;

  const currentData = $derived(data && dataPath === path ? data : null);
  const currentError = $derived(error && errorPath === path ? error : null);
  // SFTP 遠端檔案（含圖片、文字）可能很慢；Office 大檔解析較重：先顯示按鈕，按下才載入
  const gateReason = $derived.by((): "remote" | "large" | null => {
    if (!currentData) return null;
    if (isDocKind(currentData.kind)) {
      return docLoadGate(path, currentData.kind, currentData.size);
    }
    if (/^sftp:\/\//i.test(path)) return "remote";
    return null;
  });
  const waitingForClick = $derived(gateReason !== null && armedPath !== path);

  $effect(() => {
    const target = path;
    const seq = ++loadSeq;
    loading = true;
    error = null;
    errorPath = null;
    data = null;
    dataPath = null;
    armedPath = null;
    const controller = new AbortController();

    const loadBackend = () => {
      if (seq !== loadSeq || controller.signal.aborted) return;
      api
        .readPreview(target, 1100)
        .then(async (result) => {
          if (seq !== loadSeq || controller.signal.aborted) return;
          if (result.kind === "image" && result.dataUrl) {
            const ok = await preloadImage(result.dataUrl, controller.signal);
            if (seq !== loadSeq || controller.signal.aborted) return;
            if (!ok) throw new Error("image decode failed");
          }
          data = result;
          dataPath = target;
          loading = false;
        })
        .catch((err) => {
          if (seq !== loadSeq || controller.signal.aborted) return;
          error = toAppError(err);
          errorPath = target;
          loading = false;
        });
    };

    // 本機常見影片直接以 asset 協定交由 WebView <video> 串流播放
    const directVideo = directVideoUrl(target, imageExtFromPath(target));
    if (directVideo) {
      void api
        .getFileInfo(target)
        .catch(() => null)
        .then((info) => {
          if (seq !== loadSeq || controller.signal.aborted) return;
          data = { kind: "video", dataUrl: directVideo, size: info?.size ?? 0, truncated: false };
          dataPath = target;
          loading = false;
        });
      return () => controller.abort();
    }

    // 本機常見圖片直接以 asset 協定載入原檔並先完成解碼，避免經過後端縮圖與 IPC 延遲
    const direct = directImageUrl(target, imageExtFromPath(target));
    if (direct) {
      void preloadImage(direct, controller.signal).then((ok) => {
        if (seq !== loadSeq || controller.signal.aborted) return;
        if (!ok) {
          loadBackend();
          return;
        }
        void api
          .getFileInfo(target)
          .catch(() => null)
          .then((info) => {
            if (seq !== loadSeq || controller.signal.aborted) return;
            data = { kind: "image", dataUrl: direct, size: info?.size ?? 0, truncated: false };
            dataPath = target;
            loading = false;
          });
      });
      return () => controller.abort();
    }

    loadBackend();
    return () => controller.abort();
  });
</script>

<Modal
  title="{$t('dialog.previewTitle')} · {name}"
  onClose={() => app.closeDialog()}
  width="760px"
  resizable
>
  {#if loading || (!currentData && !currentError)}
    <div class="preview-state">
      <span class="spinner"></span>
      {$t("dialog.previewLoading")}
    </div>
  {:else if currentError}
    <div class="preview-state error">{$t("errors.PREVIEW_FAILED")}：{translateError(currentError, $t)}</div>
  {:else if waitingForClick && currentData}
    <div class="preview-state column">
      <span>
        {gateReason === "remote" ? $t("dialog.previewRemoteHint") : $t("dialog.previewLargeHint")}
      </span>
      <span class="preview-size">{formatSize(currentData.size)}</span>
      <button type="button" class="btn primary" onclick={() => (armedPath = path)}>
        <Icon name="eye" size={13} />
        {$t("dialog.previewLoadButton")}
      </button>
    </div>
  {:else if currentData?.kind === "image"}
    <div class="image-wrap">
      <img src={currentData.dataUrl} alt={name} />
    </div>
    <p class="hint">{$t("dialog.propSize")}：{formatSize(currentData.size)}</p>
  {:else if currentData?.kind === "video"}
    <div class="video-wrap">
      {#key path}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video src={currentData.dataUrl} controls autoplay preload="metadata"></video>
      {/key}
    </div>
    <p class="hint">{$t("dialog.propSize")}：{formatSize(currentData.size)}</p>
  {:else if currentData?.kind === "text"}
    <pre class="text-preview">{currentData.content}</pre>
    {#if currentData.truncated}
      <p class="hint">{$t("dialog.previewTruncated")} · {formatSize(currentData.size)}</p>
    {/if}
  {:else if currentData && isDocKind(currentData.kind)}
    <div class="doc-dialog-wrap">
      <DocumentPreview kind={currentData.kind} {path} size={currentData.size} />
    </div>
    <p class="hint">{$t("dialog.propSize")}：{formatSize(currentData.size)}</p>
  {:else}
    <div class="preview-state">{$t("dialog.previewUnsupported")}</div>
  {/if}
  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .preview-state {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 160px;
    color: var(--text-faint);
    font-size: 13px;
  }

  .preview-state.error {
    color: var(--danger);
  }

  .preview-state.column {
    flex-direction: column;
    gap: 10px;
  }

  .preview-size {
    font-size: 12px;
  }

  .image-wrap {
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 12px;
    max-height: 62vh;
    overflow: auto;
  }

  .image-wrap img {
    max-width: 100%;
    max-height: 58vh;
    object-fit: contain;
    border-radius: 4px;
  }

  .video-wrap {
    display: flex;
    align-items: center;
    justify-content: center;
    background: #000;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
    max-height: 62vh;
  }

  .video-wrap video {
    width: 100%;
    max-height: 60vh;
    object-fit: contain;
    display: block;
  }

  .text-preview {
    margin: 0;
    padding: 12px 14px;
    max-height: 60vh;
    overflow: auto;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }

  .doc-dialog-wrap {
    display: flex;
    flex-direction: column;
    flex: 1 1 64vh;
    min-height: 240px;
  }
</style>
