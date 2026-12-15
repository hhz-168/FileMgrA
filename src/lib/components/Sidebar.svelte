<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import type { NetworkLocation, SystemDirs } from "$lib/types";
  import { formatSize } from "$lib/utils";
  import Icon from "./Icon.svelte";

  const placeDefs: {
    key: keyof SystemDirs;
    labelKey: string;
    icon: string;
  }[] = [
    { key: "home", labelKey: "sidebar.home", icon: "home" },
    { key: "desktop", labelKey: "sidebar.desktop", icon: "desktop" },
    { key: "documents", labelKey: "sidebar.documents", icon: "documents" },
    { key: "downloads", labelKey: "sidebar.downloads", icon: "downloads" },
    { key: "pictures", labelKey: "sidebar.pictures", icon: "pictures" },
    { key: "music", labelKey: "sidebar.music", icon: "music" },
    { key: "videos", labelKey: "sidebar.videos", icon: "videos" },
  ];

  function currentPath(): string {
    return app.getActiveTab()?.path ?? "";
  }

  function openInActivePane(path: string) {
    const tab = app.getActiveTab();
    if (tab) void app.navigate(tab, path);
  }

  function openNetwork(location: NetworkLocation) {
    void app.openNetworkLocation(location);
  }

  async function deleteNetwork(location: NetworkLocation) {
    const ok = await app.confirm({
      title: $t("sidebar.deleteNetwork"),
      message: $t("dialog.networkDeleteConfirm", { values: { name: location.name } }),
      confirmLabel: $t("common.remove"),
      danger: true,
    });
    if (ok) await app.deleteNetworkLocation(location.id);
  }

  function drivePercent(total: number, available: number): number {
    if (total <= 0) return 0;
    return Math.max(0, Math.min(100, Math.round(((total - available) / total) * 100)));
  }
</script>

<aside class="sidebar">
  <div class="sidebar-scroll">
    <section>
      <h3>{$t("sidebar.places")}</h3>
      {#if app.systemDirs}
        {#each placeDefs as place (place.key)}
          {@const path = app.systemDirs?.[place.key]}
          {#if path}
            <button
              type="button"
              class="nav-item"
              class:active={currentPath() === path}
              title={path}
              onclick={() => openInActivePane(path)}
            >
              <Icon name={place.icon} size={16} />
              <span>{$t(place.labelKey)}</span>
            </button>
          {/if}
        {/each}
      {/if}
    </section>

    {#if app.drives.length > 0}
      <section>
        <h3>{$t("sidebar.drives")}</h3>
        {#each app.drives as drive (drive.path)}
          <button
            type="button"
            class="nav-item drive-item"
            class:active={currentPath() === drive.path}
            title={drive.path}
            onclick={() => openInActivePane(drive.path)}
          >
            <Icon name="hard-drive" size={16} />
            <span class="drive-text">
              <span class="label">{drive.name || drive.path}</span>
              <span class="sub">
                {$t("sidebar.driveFree", {
                  values: {
                    free: formatSize(drive.availableSpace),
                    total: formatSize(drive.totalSpace),
                  },
                })}
              </span>
              <span class="usage">
                <span
                  class="usage-fill"
                  class:warn={drive.totalSpace > 0 &&
                    (drive.totalSpace - drive.availableSpace) / drive.totalSpace > 0.9}
                  style="width: {drivePercent(drive.totalSpace, drive.availableSpace)}%"
                ></span>
              </span>
            </span>
          </button>
        {/each}
      </section>
    {/if}

    <section>
      <div class="section-head">
        <h3>{$t("sidebar.network")}</h3>
        <button
          type="button"
          class="icon-btn tiny"
          title={$t("sidebar.addNetwork")}
          aria-label={$t("sidebar.addNetwork")}
          onclick={() => (app.dialog = { type: "network", editing: null })}
        >
          <Icon name="plus" size={15} />
        </button>
      </div>
      {#if app.networkLocations.length === 0}
        <div class="empty-hint">{$t("sidebar.noNetwork")}</div>
      {:else}
        {#each app.networkLocations as location (location.id)}
          <div class="network-row" class:active={app.mountedNetworks[location.id] === currentPath()}>
            <button
              type="button"
              class="nav-item network-main"
              title={location.address}
              onclick={() => openNetwork(location)}
            >
              <Icon name={location.kind === "webdav" ? "globe" : "network"} size={16} />
              <span class="network-text">
                <span class="label">{location.name}</span>
                {#if app.mountedNetworks[location.id]}
                  <span class="sub mounted">{$t("sidebar.mounted")}</span>
                {/if}
              </span>
            </button>
            <div class="network-actions">
              {#if app.mountedNetworks[location.id]}
                <button
                  type="button"
                  class="icon-btn tiny"
                  title={$t("sidebar.unmount")}
                  aria-label={$t("sidebar.unmount")}
                  onclick={() => void app.unmountNetwork(location)}
                >
                  <Icon name="unplug" size={14} />
                </button>
              {:else}
                <button
                  type="button"
                  class="icon-btn tiny"
                  title={$t("sidebar.mount")}
                  aria-label={$t("sidebar.mount")}
                  onclick={() => void app.mountNetwork(location, true)}
                >
                  <Icon name="plug" size={14} />
                </button>
              {/if}
              <button
                type="button"
                class="icon-btn tiny"
                title={$t("sidebar.editNetwork")}
                aria-label={$t("sidebar.editNetwork")}
                onclick={() => (app.dialog = { type: "network", editing: location })}
              >
                <Icon name="edit" size={14} />
              </button>
              <button
                type="button"
                class="icon-btn tiny danger"
                title={$t("sidebar.deleteNetwork")}
                aria-label={$t("sidebar.deleteNetwork")}
                onclick={() => void deleteNetwork(location)}
              >
                <Icon name="trash" size={14} />
              </button>
            </div>
          </div>
        {/each}
      {/if}
    </section>
  </div>
</aside>

<style>
  .sidebar {
    width: 228px;
    flex: none;
    background: var(--bg-panel);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .sidebar-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 10px 8px 16px;
  }

  section {
    margin-bottom: 14px;
  }

  h3 {
    margin: 0 0 6px;
    padding: 0 8px;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-right: 2px;
  }

  .section-head h3 {
    margin-bottom: 6px;
  }

  .nav-item {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    min-height: 32px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    color: var(--text);
    font-size: 13px;
    text-align: left;
    transition: background var(--transition-fast);
  }

  .nav-item:hover {
    background: var(--bg-hover);
  }

  .nav-item.active {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 550;
  }

  .drive-text,
  .network-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
    gap: 1px;
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sub {
    font-size: 11px;
    color: var(--text-faint);
    font-weight: 400;
  }

  .sub.mounted {
    color: var(--success);
  }

  .usage {
    display: block;
    height: 3px;
    margin-top: 3px;
    border-radius: 999px;
    background: var(--bg-elevated);
    overflow: hidden;
  }

  .usage-fill {
    display: block;
    height: 100%;
    background: var(--accent);
    border-radius: 999px;
  }

  .usage-fill.warn {
    background: var(--danger);
  }

  .network-row {
    position: relative;
    display: flex;
    align-items: center;
    border-radius: var(--radius-sm);
  }

  .network-row.active {
    background: var(--accent-soft);
  }

  .network-row.active .network-main {
    color: var(--accent);
    font-weight: 550;
  }

  .network-main {
    flex: 1;
    min-width: 0;
    padding-right: 4px;
  }

  .network-actions {
    display: none;
    align-items: center;
    gap: 1px;
    padding-right: 4px;
  }

  .network-row:hover .network-actions,
  .network-row:focus-within .network-actions {
    display: flex;
  }

  .icon-btn.tiny {
    width: 24px;
    height: 24px;
    border-radius: 5px;
  }

  .icon-btn.tiny.danger:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .empty-hint {
    padding: 4px 8px 8px;
    font-size: 12px;
    color: var(--text-faint);
  }
</style>
