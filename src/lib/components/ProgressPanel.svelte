<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import Icon from "./Icon.svelte";
  import { basename, formatSize } from "$lib/utils";

  function percent(op: { current: number; total: number; bytesDone: number; bytesTotal: number }) {
    if (op.bytesTotal > 0) {
      return Math.min(100, Math.round((op.bytesDone / op.bytesTotal) * 100));
    }
    if (op.total > 0) {
      return Math.min(100, Math.round((op.current / op.total) * 100));
    }
    return 0;
  }
</script>

{#if app.operations.length > 0}
  <div class="progress-panel">
    {#each app.operations as op (op.opId)}
      <div class="op-card">
        <div class="op-head">
          <span class="op-title">
            <span class="spinner"></span>
            {$t(`op.${op.kind === "copy" ? "copying" : op.kind === "move" ? "moving" : "deleting"}`)}
          </span>
          {#if op.kind !== "delete"}
            <button
              type="button"
              class="mini-btn"
              onclick={() => void app.cancelOperation(op.opId)}
            >
              {$t("op.cancel")}
            </button>
          {/if}
        </div>
        <div class="progress-track">
          <div class="progress-fill" style="width: {percent(op)}%"></div>
        </div>
        <div class="op-meta">
          <span>{op.total > 0 ? $t("op.progress", { values: { current: op.current, total: op.total } }) : ""}</span>
          {#if op.bytesTotal > 0}
            <span>{formatSize(op.bytesDone)} / {formatSize(op.bytesTotal)}</span>
          {/if}
        </div>
        {#if op.currentFile}
          <div class="op-file" title={op.currentFile}>
            {$t("op.currentFile", { values: { name: basename(op.currentFile) } })}
          </div>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .progress-panel {
    position: fixed;
    right: 14px;
    bottom: calc(var(--statusbar-height) + 12px);
    z-index: 800;
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 300px;
    max-width: calc(100vw - 28px);
  }

  .op-card {
    padding: 10px 12px;
    background: var(--bg-panel);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    box-shadow: var(--shadow-md);
    font-size: 12.5px;
  }

  .op-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 7px;
  }

  .op-title {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-weight: 600;
  }

  .mini-btn {
    padding: 2px 8px;
    border: 1px solid var(--border-strong);
    border-radius: 5px;
    font-size: 11.5px;
    color: var(--text-muted);
  }
  .mini-btn:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .progress-track {
    height: 5px;
    border-radius: 999px;
    background: var(--bg-elevated);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--accent);
    transition: width 160ms linear;
  }

  .op-meta {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin-top: 6px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .op-file {
    margin-top: 3px;
    color: var(--text-faint);
    font-size: 11.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
