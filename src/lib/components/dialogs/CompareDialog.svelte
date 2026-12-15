<script lang="ts">
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError, CompareResult } from "$lib/types";
  import { basename, formatSize } from "$lib/utils";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  let { pathA, pathB }: { pathA: string; pathB: string } = $props();

  let result = $state<CompareResult | null>(null);
  let error = $state<AppError | null>(null);
  let loading = $state(true);

  $effect(() => {
    const a = pathA;
    const b = pathB;
    loading = true;
    error = null;
    result = null;
    api
      .compareFiles(a, b)
      .then((data) => {
        result = data;
        loading = false;
      })
      .catch((err) => {
        error = toAppError(err);
        loading = false;
      });
  });

  const nameA = $derived(basename(pathA));
  const nameB = $derived(basename(pathB));
  const addedCount = $derived(result ? result.lines.filter((line) => line.kind === "add").length : 0);
  const removedCount = $derived(result ? result.lines.filter((line) => line.kind === "del").length : 0);
</script>

<Modal title={$t("dialog.compareTitle")} onClose={() => app.closeDialog()} width="880px">
  <div class="file-heads">
    <div class="file-head">
      <span class="head-label">{$t("dialog.compareA")}</span>
      <span class="head-name" title={pathA}>{nameA}</span>
    </div>
    <div class="file-head">
      <span class="head-label">{$t("dialog.compareB")}</span>
      <span class="head-name" title={pathB}>{nameB}</span>
    </div>
  </div>

  {#if loading}
    <div class="compare-state">
      <span class="spinner"></span>
      {$t("dialog.compareLoading")}
    </div>
  {:else if error}
    <div class="compare-state error">{$t("errors.PREVIEW_FAILED")}：{translateError(error, $t)}</div>
  {:else if result}
    {#if result.same}
      <div class="compare-state same">
        <Icon name="check" size={18} />
        {$t("dialog.compareSame")}
      </div>
    {:else if result.binary}
      <div class="compare-state warn">
        <Icon name="alert" size={18} />
        {$t("dialog.compareBinary")}
        <span class="sizes">{formatSize(result.sizeA)} · {formatSize(result.sizeB)}</span>
      </div>
    {:else if result.truncated}
      <div class="compare-state warn">
        <Icon name="alert" size={18} />
        {$t("dialog.compareTruncated")}
        <span class="sizes">{formatSize(result.sizeA)} · {formatSize(result.sizeB)}</span>
      </div>
    {:else}
      <div class="diff-summary">
        <span>{$t("dialog.compareDifferent")}</span>
        <span>{$t("dialog.compareSummary", { values: { added: addedCount, removed: removedCount } })}</span>
      </div>
      <div class="diff-view" role="region" aria-label={$t("dialog.compareTitle")}>
        {#each result.lines as line, index (index)}
          <div class="diff-line {line.kind}">
            <span class="line-no">{line.aLine ?? ""}</span>
            <span class="line-no">{line.bLine ?? ""}</span>
            <span class="line-sign">{line.kind === "add" ? "+" : line.kind === "del" ? "-" : " "}</span>
            <span class="line-text">{line.text}</span>
          </div>
        {/each}
      </div>
    {/if}
  {/if}

  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .file-heads {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
    margin-bottom: 12px;
  }

  .file-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
  }

  .head-label {
    flex: none;
    font-size: 11px;
    font-weight: 700;
    color: var(--text-faint);
    text-transform: uppercase;
  }

  .head-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 550;
  }

  .compare-state {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 160px;
    color: var(--text-muted);
    font-size: 13px;
    flex-direction: column;
    text-align: center;
  }

  .compare-state.same {
    color: var(--success);
  }

  .compare-state.warn {
    color: var(--warning);
  }

  .compare-state.error {
    color: var(--danger);
  }

  .sizes {
    color: var(--text-faint);
    font-size: 12px;
  }

  .diff-summary {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 8px;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .diff-view {
    max-height: 52vh;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.55;
    user-select: text;
  }

  .diff-line {
    display: grid;
    grid-template-columns: 44px 44px 20px minmax(0, 1fr);
    align-items: start;
    padding: 1px 0;
  }

  .diff-line.add {
    background: var(--success-soft);
  }

  .diff-line.del {
    background: var(--danger-soft);
  }

  .line-no {
    padding: 0 6px;
    text-align: right;
    color: var(--text-faint);
    user-select: none;
  }

  .line-sign {
    text-align: center;
    font-weight: 700;
    color: var(--text-muted);
  }

  .diff-line.add .line-sign {
    color: var(--success);
  }

  .diff-line.del .line-sign {
    color: var(--danger);
  }

  .line-text {
    white-space: pre-wrap;
    word-break: break-word;
    padding-right: 8px;
  }
</style>
