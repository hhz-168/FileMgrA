<script lang="ts">
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app, supportsPosixPermissions } from "$lib/state/app.svelte";
  import type { AppError, DirStats, FileInfo } from "$lib/types";
  import { formatDate, formatSize } from "$lib/utils";
  import Modal from "../Modal.svelte";

  let { path }: { path: string } = $props();

  let info = $state<FileInfo | null>(null);
  let error = $state<AppError | null>(null);
  let loading = $state(true);
  let dirStats = $state<DirStats | null>(null);
  let statsLoading = $state(false);

  $effect(() => {
    const target = path;
    loading = true;
    error = null;
    api
      .getFileInfo(target)
      .then((result) => {
        info = result;
        loading = false;
        if (result.isDir) {
          dirStats = null;
          statsLoading = true;
          api
            .dirStats(result.path)
            .then((stats) => {
              dirStats = stats;
              statsLoading = false;
            })
            .catch(() => {
              statsLoading = false;
            });
        }
      })
      .catch((err) => {
        error = toAppError(err);
        loading = false;
      });
  });

  const currentPath = $derived(info?.path ?? "");

  const typeText = $derived.by(() => {
    if (!info) return "";
    if (info.isDir) return $t("list.folder");
    return info.extension ? `${$t("list.file")} (${info.extension.toUpperCase()})` : $t("list.file");
  });
</script>

<Modal title={$t("dialog.propertiesTitle")} onClose={() => app.closeDialog()} width="520px">
  {#if loading}
    <div class="loading-row"><span class="spinner"></span> {$t("common.loading")}</div>
  {:else if error}
    <p class="dialog-message error-text">{translateError(error, $t)}</p>
  {:else if info}
    <dl class="info-grid">
      <dt>{$t("dialog.propName")}</dt>
      <dd>{info.name}</dd>
      <dt>{$t("dialog.propPath")}</dt>
      <dd>{info.path}</dd>
      <dt>{$t("dialog.propType")}</dt>
      <dd>{typeText}</dd>
      {#if info.isDir}
        <dt>{$t("dialog.propSize")}</dt>
        <dd>
          {#if statsLoading}
            {$t("dialog.propCalculating")}
          {:else if dirStats}
            {$t("dialog.propSizeWithBytes", {
              values: { size: formatSize(dirStats.size), bytes: dirStats.size.toLocaleString() },
            })}
          {:else}
            —
          {/if}
        </dd>
        <dt>{$t("dialog.propContents")}</dt>
        <dd>
          {#if statsLoading}
            {$t("dialog.propCalculating")}
          {:else if dirStats}
            {$t("dialog.propContentsSummary", {
              values: { files: dirStats.files.toLocaleString(), folders: dirStats.folders.toLocaleString() },
            })}
          {:else}
            —
          {/if}
        </dd>
      {:else}
        <dt>{$t("dialog.propSize")}</dt>
        <dd>
          {$t("dialog.propSizeWithBytes", {
            values: { size: formatSize(info.size), bytes: info.size.toLocaleString() },
          })}
        </dd>
      {/if}
      {#if info.created != null}
        <dt>{$t("dialog.propCreated")}</dt>
        <dd>{formatDate(info.created, app.locale)}</dd>
      {/if}
      {#if info.modified != null}
        <dt>{$t("dialog.propModified")}</dt>
        <dd>{formatDate(info.modified, app.locale)}</dd>
      {/if}
      {#if info.accessed != null}
        <dt>{$t("dialog.propAccessed")}</dt>
        <dd>{formatDate(info.accessed, app.locale)}</dd>
      {/if}
      <dt>{$t("dialog.propReadonly")}</dt>
      <dd>{info.readonly ? $t("dialog.valueYes") : $t("dialog.valueNo")}</dd>
      <dt>{$t("dialog.propHidden")}</dt>
      <dd>{info.isHidden ? $t("dialog.valueYes") : $t("dialog.valueNo")}</dd>
      {#if info.mode}
        <dt>{$t("dialog.propPermissions")}</dt>
        <dd class="perm-value">
          <span class="perm-mode">{info.mode}</span>
          {#if supportsPosixPermissions(info.path)}
            <button
              type="button"
              class="link-btn"
              onclick={() => app.openPermissions([currentPath])}
            >
              {$t("dialog.permissionEdit")}
            </button>
          {/if}
        </dd>
      {/if}
      {#if info.isSymlink}
        <dt>{$t("list.symlink")}</dt>
        <dd>{info.linkTarget ?? "—"}</dd>
      {/if}
    </dl>
  {/if}
  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .loading-row {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-muted);
    padding: 12px 0;
  }

  .error-text {
    color: var(--danger);
  }

  .perm-value {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .perm-mode {
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .link-btn {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    font-size: 12px;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .link-btn:hover {
    color: var(--accent-hover);
  }
</style>
