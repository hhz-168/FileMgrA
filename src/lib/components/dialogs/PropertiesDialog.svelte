<script lang="ts">
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { commonMode, dateRange, mixedBoolean, propertyTypeKeys } from "$lib/propertiesSummary";
  import { app, supportsPosixPermissions } from "$lib/state/app.svelte";
  import type { AppError, PropertiesInfo, PropertiesProgress, PropertiesStats } from "$lib/types";
  import { formatDate, formatSize } from "$lib/utils";
  import Modal from "../Modal.svelte";

  let { paths }: { paths: string[] } = $props();
  let info = $state<PropertiesInfo | null>(null);
  let stats = $state<PropertiesStats | null>(null);
  let progress = $state<PropertiesProgress | null>(null);
  let error = $state<AppError | null>(null);
  let statsError = $state<AppError | null>(null);
  let loading = $state(true);
  let statsLoading = $state(false);

  $effect(() => {
    const targetPaths = untrack(() => [...paths]);
    const opId = `properties-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
    let disposed = false;
    let finished = false;
    let unlisten: UnlistenFn | null = null;
    loading = true;
    statsLoading = false;
    error = null;
    statsError = null;
    info = null;
    stats = null;
    progress = null;

    const beginPromise = api.beginPropertiesStats(opId);
    void (async () => {
      try {
        await beginPromise;
        if (disposed) return;
        unlisten = await listen<PropertiesProgress>("properties-progress", (event) => {
          if (!disposed && event.payload.opId === opId) progress = event.payload;
        });
        if (disposed) {
          unlisten();
          unlisten = null;
          return;
        }
        const result = await api.propertiesInfo(opId, targetPaths);
        if (disposed) return;
        info = result;
        loading = false;
        if (result.items.length === 0) {
          const failure = result.errors[0];
          error = failure ? { code: failure.code, message: failure.message } : { code: "NOT_FOUND", message: "not found" };
          finished = true;
          return;
        }
        const needsStats = result.items.length > 1 || result.items[0].isDir;
        if (!needsStats) {
          finished = true;
          return;
        }
        statsLoading = true;
        try {
          const aggregate = await api.propertiesStats(opId, targetPaths);
          if (!disposed) stats = aggregate;
        } catch (err) {
          if (!disposed) statsError = toAppError(err);
        } finally {
          finished = true;
          if (!disposed) statsLoading = false;
        }
      } catch (err) {
        finished = true;
        if (!disposed) {
          error = toAppError(err);
          loading = false;
          statsLoading = false;
        }
      }
    })();

    return () => {
      disposed = true;
      unlisten?.();
      unlisten = null;
      // 立即取消後端掃描並釋放 registry；begin 尚未完成時等它完成再釋放，
      // 避免快速開關留下旗標。執行中任務持有 Arc，仍會收到取消。
      void beginPromise
        .catch(() => {})
        .then(async () => {
          if (!finished) await api.cancelOperation(opId).catch(() => {});
          await api.endPropertiesStats(opId).catch(() => {});
        });
    };
  });

  const items = $derived(info?.items ?? []);
  const single = $derived(items.length === 1 ? items[0] : null);
  const isMultiple = $derived(paths.length > 1);

  function typeLabel(key: string): string {
    if (key === "folder") return $t("list.folder");
    if (key === "file") return $t("list.file");
    return `${$t("list.file")} (${key.slice(4)})`;
  }

  const typeText = $derived.by(() => {
    if (!info || items.length === 0) return "";
    const labels = propertyTypeKeys(items).map(typeLabel);
    if (labels.length === 1) return labels[0];
    const shown = labels.slice(0, 6).join("、");
    const suffix = labels.length > 6 ? "…" : "";
    return `${$t("dialog.propMultipleTypes")}（${shown}${suffix}）`;
  });

  const selectedNames = $derived.by(() => {
    const names = items.map((item) => item.name);
    return names.length <= 3 ? names.join("、") : `${names.slice(0, 3).join("、")}…`;
  });

  function mixedText(value: boolean | "mixed"): string {
    if (value === "mixed") return $t("dialog.propMixed");
    return value ? $t("dialog.valueYes") : $t("dialog.valueNo");
  }

  function rangeText(field: "created" | "modified" | "accessed"): string | null {
    const range = dateRange(items, field);
    if (!range) return null;
    const earliest = formatDate(range.earliest, app.locale);
    const latest = formatDate(range.latest, app.locale);
    return earliest === latest ? earliest : `${earliest} – ${latest}`;
  }

  const createdText = $derived(rangeText("created"));
  const modifiedText = $derived(rangeText("modified"));
  const accessedText = $derived(rangeText("accessed"));
  const readonlyText = $derived(mixedText(mixedBoolean(items.map((item) => item.readonly))));
  const hiddenText = $derived(mixedText(mixedBoolean(items.map((item) => item.isHidden))));
  const mode = $derived(commonMode(items));
  const canEditPermissions = $derived(items.length > 0 && items.every((item) => supportsPosixPermissions(item.path)));
  const partialErrors = $derived([...(info?.errors ?? []), ...(stats?.errors ?? [])]);
  const incomplete = $derived(Boolean(stats?.incomplete || partialErrors.length > 0));
</script>

<Modal title={$t("dialog.propertiesTitle")} onClose={() => app.closeDialog()} width="560px">
  {#if loading}
    <div class="loading-row"><span class="spinner"></span> {$t("common.loading")}</div>
  {:else if error && !info?.items.length}
    <p class="dialog-message error-text">{translateError(error, $t)}</p>
  {:else if info}
    <dl class="info-grid">
      <dt>{$t("dialog.propName")}</dt>
      <dd>{single ? single.name : $t("dialog.propItemCount", { values: { count: paths.length } })}</dd>

      {#if isMultiple}
        <dt>{$t("dialog.propSelected")}</dt>
        <dd>{selectedNames}</dd>
        <dt>{$t("dialog.propItems")}</dt>
        <dd>{$t("dialog.propContentsSummary", { values: { files: info.selectedFiles.toLocaleString(), folders: info.selectedFolders.toLocaleString() } })}</dd>
        <dt>{$t("dialog.propLocation")}</dt>
        <dd>{info.location ?? $t("dialog.propMultipleLocations")}</dd>
      {:else if single}
        <dt>{$t("dialog.propPath")}</dt>
        <dd>{single.path}</dd>
      {/if}

      <dt>{$t("dialog.propType")}</dt>
      <dd>{typeText}</dd>

      <dt>{$t("dialog.propSize")}</dt>
      <dd>
        {#if stats}
          {$t("dialog.propSizeWithBytes", { values: { size: formatSize(stats.totalSize), bytes: stats.totalSize.toLocaleString() } })}
        {:else if statsLoading}
          <span class="spinner"></span> {$t("dialog.propCalculating")}
          {#if progress}
            <span class="muted">（{$t("dialog.propProgress", { values: { processed: progress.processedRoots, total: progress.totalRoots, scanned: (progress.containedFiles + progress.containedFolders).toLocaleString(), size: formatSize(progress.totalSize) } })}）</span>
          {/if}
        {:else if single}
          {$t("dialog.propSizeWithBytes", { values: { size: formatSize(single.size), bytes: single.size.toLocaleString() } })}
        {:else}
          —
        {/if}
      </dd>

      {#if isMultiple || single?.isDir}
        <dt>{$t("dialog.propContents")}</dt>
        <dd>
          {#if stats}
            {$t("dialog.propContentsSummary", { values: { files: stats.containedFiles.toLocaleString(), folders: stats.containedFolders.toLocaleString() } })}
          {:else if statsLoading && progress}
            {$t("dialog.propContentsSummary", { values: { files: progress.containedFiles.toLocaleString(), folders: progress.containedFolders.toLocaleString() } })}
            <span class="muted">（<span class="spinner"></span> {$t("dialog.propCalculating")}）</span>
          {:else if statsLoading}
            <span class="spinner"></span> {$t("dialog.propCalculating")}
          {:else}
            —
          {/if}
        </dd>
      {/if}

      {#if createdText}
        <dt>{$t("dialog.propCreated")}</dt>
        <dd>{createdText}</dd>
      {/if}
      {#if modifiedText}
        <dt>{$t("dialog.propModified")}</dt>
        <dd>{modifiedText}</dd>
      {/if}
      {#if accessedText}
        <dt>{$t("dialog.propAccessed")}</dt>
        <dd>{accessedText}</dd>
      {/if}

      <dt>{$t("dialog.propReadonly")}</dt>
      <dd>{readonlyText}</dd>
      <dt>{$t("dialog.propHidden")}</dt>
      <dd>{hiddenText}</dd>

      {#if mode}
        <dt>{$t("dialog.propPermissions")}</dt>
        <dd class="perm-value">
          <span class="perm-mode">{mode === "mixed" ? $t("dialog.propMixed") : mode}</span>
          {#if canEditPermissions}
            <button type="button" class="link-btn" onclick={() => app.openPermissions(items.map((item) => item.path))}>
              {$t("dialog.permissionEdit")}
            </button>
          {/if}
        </dd>
      {/if}

      {#if single?.isSymlink}
        <dt>{$t("list.symlink")}</dt>
        <dd>{single.linkTarget ?? "—"}</dd>
      {/if}
    </dl>

    {#if statsError}
      <p class="dialog-message error-text">{translateError(statsError, $t)}</p>
    {:else if incomplete}
      <p class="dialog-message warning-text">{$t("dialog.propIncomplete", { values: { count: partialErrors.length } })}</p>
      {#if partialErrors.length > 0}
        <ul class="error-list">
          {#each partialErrors.slice(0, 3) as failure}
            <li>{failure.path}</li>
          {/each}
        </ul>
      {/if}
    {/if}
  {/if}
  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>{$t("common.close")}</button>
  </div>
</Modal>

<style>
  .loading-row { display: flex; align-items: center; gap: 8px; color: var(--text-muted); padding: 12px 0; }
  .error-text { color: var(--danger); }
  .warning-text { color: var(--warning, var(--text-muted)); }
  .muted { color: var(--text-muted); }
  .error-list { margin: 4px 0 0; padding-left: 18px; color: var(--text-muted); font-size: 12px; word-break: break-all; }
  .perm-value { display: flex; align-items: center; gap: 10px; }
  .perm-mode { font-family: var(--font-mono); font-size: 12px; }
  .link-btn { padding: 0; border: none; background: none; color: var(--accent); font-size: 12px; cursor: pointer; text-decoration: underline; text-underline-offset: 2px; }
  .link-btn:hover { color: var(--accent-hover); }
</style>
