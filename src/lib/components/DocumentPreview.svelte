<script lang="ts">
  import { t } from "svelte-i18n";
  import { toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import {
    maxBytesFor,
    PreviewAborted,
    readFileInChunks,
    type DocKind,
  } from "$lib/preview/fileBytes";
  import { formatSize } from "$lib/utils";
  import PdfView from "./preview/PdfView.svelte";
  import SandboxedDoc from "./preview/SandboxedDoc.svelte";
  import XlsxView from "./preview/XlsxView.svelte";

  let { kind, path, size }: { kind: DocKind; path: string; size: number } = $props();

  let bytes = $state<Uint8Array<ArrayBuffer> | null>(null);
  let loaded = $state(0);
  let showProgress = $state(false);
  let errorText = $state<string | null>(null);
  let errorDetail = $state<string | undefined>(undefined);

  const tooLarge = $derived(size > maxBytesFor(kind));
  const percent = $derived(size > 0 ? Math.min(100, Math.floor((loaded / size) * 100)) : 0);

  function handleError(err: unknown) {
    if (err instanceof PreviewAborted) return;
    if (err && typeof err === "object" && "code" in err) {
      errorText = translateError(toAppError(err), $t);
      errorDetail = undefined;
      return;
    }
    errorText = $t("dialog.previewRenderFailed");
    errorDetail = err instanceof Error ? err.message : String(err);
  }

  $effect(() => {
    const target = path;
    const targetKind = kind;
    const targetSize = size;
    bytes = null;
    loaded = 0;
    showProgress = false;
    errorText = null;
    errorDetail = undefined;
    if (targetKind === "pdf" || targetSize > maxBytesFor(targetKind)) return;

    // 小檔案讀取很快，延遲顯示進度可避免切換選取時閃一下
    const progressTimer = setTimeout(() => {
      showProgress = true;
    }, 200);
    const controller = new AbortController();
    readFileInChunks(target, targetSize, {
      signal: controller.signal,
      onProgress: (value) => {
        loaded = value;
      },
    })
      .then((result) => {
        if (!controller.signal.aborted) bytes = result;
      })
      .catch((err) => {
        // 切換檔案時 cleanup 會 abort；舊請求的失敗不可覆蓋新檔案的狀態
        if (!controller.signal.aborted) handleError(err);
      });
    return () => {
      clearTimeout(progressTimer);
      controller.abort();
    };
  });
</script>

{#if errorText}
  <div class="doc-state error" title={errorDetail}>{errorText}</div>
{:else if tooLarge}
  <div class="doc-state">
    {$t("dialog.previewTooLarge", { values: { size: formatSize(size) } })}
  </div>
{:else if kind === "pdf"}
  {#key path}
    <PdfView {path} {size} onError={handleError} />
  {/key}
{:else if !bytes && showProgress}
  <div class="doc-state">
    <span class="spinner"></span>
    <span>{$t("dialog.previewLoadingProgress", { values: { percent } })}</span>
  </div>
{:else if !bytes}
  <div class="doc-state"></div>
{:else if kind === "xlsx"}
  {#key bytes}
    <XlsxView {bytes} {path} onError={handleError} />
  {/key}
{:else}
  {#key bytes}
    <SandboxedDoc {kind} {bytes} {path} onError={handleError} />
  {/key}
{/if}

<style>
  .doc-state {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 140px;
    color: var(--text-faint);
    font-size: 12.5px;
    text-align: center;
    padding: 12px;
  }

  .doc-state.error {
    color: var(--danger);
  }
</style>
