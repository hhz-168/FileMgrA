<script lang="ts">
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError, PreviewData } from "$lib/types";
  import { formatSize } from "$lib/utils";
  import Modal from "../Modal.svelte";

  let { path, name }: { path: string; name: string } = $props();

  let data = $state<PreviewData | null>(null);
  let error = $state<AppError | null>(null);
  let loading = $state(true);

  $effect(() => {
    const target = path;
    loading = true;
    error = null;
    data = null;
    api
      .readPreview(target, 1100)
      .then((result) => {
        data = result;
        loading = false;
      })
      .catch((err) => {
        error = toAppError(err);
        loading = false;
      });
  });
</script>

<Modal title="{$t('dialog.previewTitle')} · {name}" onClose={() => app.closeDialog()} width="760px">
  {#if loading}
    <div class="preview-state">
      <span class="spinner"></span>
      {$t("dialog.previewLoading")}
    </div>
  {:else if error}
    <div class="preview-state error">{$t("errors.PREVIEW_FAILED")}：{translateError(error, $t)}</div>
  {:else if data?.kind === "image"}
    <div class="image-wrap">
      <img src={data.dataUrl} alt={name} />
    </div>
    <p class="hint">{$t("dialog.propSize")}：{formatSize(data.size)}</p>
  {:else if data?.kind === "text"}
    <pre class="text-preview">{data.content}</pre>
    {#if data.truncated}
      <p class="hint">{$t("dialog.previewTruncated")} · {formatSize(data.size)}</p>
    {/if}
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
</style>
