<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import { formatSize } from "$lib/utils";
  import Icon from "./Icon.svelte";

  const tab = $derived(app.getActiveTab());
  const entries = $derived(tab ? app.getDisplayEntries(tab) : []);
  const dirCount = $derived(entries.filter((entry) => entry.isDir).length);
  const fileCount = $derived(entries.length - dirCount);
  const selectedSet = $derived(new Set(tab?.selection ?? []));
  const selectedEntries = $derived(
    selectedSet.size > 0 ? entries.filter((entry) => selectedSet.has(entry.path)) : []
  );
  const selectedSize = $derived(
    selectedEntries.reduce((sum, entry) => sum + (entry.isDir ? 0 : entry.size), 0)
  );
</script>

<footer class="statusbar">
  <div class="left">
    {#if tab?.search}
      <span class="stat">
        <Icon name="search" size={13} />
        {$t("status.searchResults", { values: { count: entries.length } })}
      </span>
    {:else if tab?.listing}
      <span class="stat">
        <Icon name="folder" size={13} />
        {$t("status.folders", { values: { count: dirCount } })}
      </span>
      <span class="dot">·</span>
      <span class="stat">
        <Icon name="file" size={13} />
        {$t("status.files", { values: { count: fileCount } })}
      </span>
    {:else}
      <span class="stat">{$t("status.ready")}</span>
    {/if}

    {#if selectedEntries.length > 0}
      <span class="dot">·</span>
      <span class="stat selected">
        {#if app.hasColumn("size")}
          {$t("status.selected", {
            values: { count: selectedEntries.length, size: formatSize(selectedSize) },
          })}
        {:else}
          {$t("status.selectedCount", { values: { count: selectedEntries.length } })}
        {/if}
      </span>
    {/if}
  </div>

  <div class="right">
    {#if tab?.loading}
      <span class="stat loading">
        <span class="spinner small"></span>
        {$t("status.loading")}
      </span>
    {/if}
    {#if app.diskSpace}
      <span class="stat" title={app.diskSpace.mountPoint}>
        <Icon name="hard-drive" size={13} />
        {$t("status.free", {
          values: {
            free: formatSize(app.diskSpace.available),
            total: formatSize(app.diskSpace.total),
          },
        })}
      </span>
    {/if}
  </div>
</footer>

<style>
  .statusbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    height: var(--statusbar-height);
    padding: 0 12px;
    background: var(--bg-panel);
    border-top: 1px solid var(--border);
    color: var(--text-muted);
    font-size: 11.5px;
    flex: none;
    overflow: hidden;
  }

  .left,
  .right {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    white-space: nowrap;
  }

  .stat {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .stat.selected {
    color: var(--accent);
    font-weight: 550;
  }

  .stat.loading {
    color: var(--accent);
  }

  .dot {
    color: var(--text-faint);
  }

  .spinner.small {
    width: 10px;
    height: 10px;
    border-width: 1.5px;
  }
</style>
