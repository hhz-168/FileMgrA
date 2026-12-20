<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import type { NetworkLocation, SystemDirs } from "$lib/types";
  import { COMPUTER_PATH, formatSize, isWindowsOs } from "$lib/utils";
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

  let sidebarEl = $state<HTMLElement | null>(null);

  function startResize(event: PointerEvent) {
    if (event.button !== 0 || !sidebarEl) return;
    event.preventDefault();
    event.stopPropagation();
    const startX = event.clientX;
    const startWidth = sidebarEl.getBoundingClientRect().width;
    const onMove = (ev: PointerEvent) => {
      app.setSidebarWidth(startWidth + (ev.clientX - startX));
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      document.body.classList.remove("resizing-sidebar");
    };
    document.body.classList.add("resizing-sidebar");
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }
</script>

<aside class="sidebar" bind:this={sidebarEl} style="width: {app.sidebarWidth}px">
  <div
    class="sidebar-resizer"
    role="separator"
    aria-orientation="vertical"
    aria-label={$t("sidebar.resizeSidebar")}
    title={$t("sidebar.resizeSidebar")}
    onpointerdown={startResize}
    ondblclick={() => app.resetSidebarWidth()}
  ></div>
  <div class="sidebar-head">
    <span class="sidebar-title">{$t("sidebar.navigation")}</span>
    <button
      type="button"
      class="icon-btn sidebar-collapse-btn"
      title={$t("sidebar.collapse")}
      aria-label={$t("sidebar.collapse")}
      onclick={() => app.toggleSidebar()}
    >
      <Icon name="sidebar" size={16} />
    </button>
  </div>
  <div class="sidebar-scroll">
    <section>
      <button
        type="button"
        class="section-toggle"
        aria-expanded={!app.sidebarCollapsed.places}
        onclick={() => app.toggleSidebarSection("places")}
      >
        <span class="chevron" class:collapsed={app.sidebarCollapsed.places}>
          <Icon name="chevron-down" size={13} />
        </span>
        <h3>{$t("sidebar.places")}</h3>
      </button>
      {#if !app.sidebarCollapsed.places && app.systemDirs}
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

    {#if isWindowsOs() || app.drives.length > 0}
      <section>
        <button
          type="button"
          class="section-toggle"
          aria-expanded={!app.sidebarCollapsed.drives}
          onclick={() => app.toggleSidebarSection("drives")}
        >
          <span class="chevron" class:collapsed={app.sidebarCollapsed.drives}>
            <Icon name="chevron-down" size={13} />
          </span>
          <h3>{$t("sidebar.drives")}</h3>
        </button>
        {#if !app.sidebarCollapsed.drives}
          {#if isWindowsOs()}
            <button
              type="button"
              class="nav-item"
              class:active={currentPath() === COMPUTER_PATH}
              title={$t("sidebar.computer")}
              onclick={() => openInActivePane(COMPUTER_PATH)}
            >
              <Icon name="computer" size={16} />
              <span>{$t("sidebar.computer")}</span>
            </button>
          {/if}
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
              <span class="label">{app.driveLabel(drive)}</span>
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
        {/if}
      </section>
    {/if}

    <section>
      <div class="section-head">
        <button
          type="button"
          class="section-toggle"
          aria-expanded={!app.sidebarCollapsed.network}
          onclick={() => app.toggleSidebarSection("network")}
        >
          <span class="chevron" class:collapsed={app.sidebarCollapsed.network}>
            <Icon name="chevron-down" size={13} />
          </span>
          <h3>{$t("sidebar.network")}</h3>
        </button>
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
      {#if app.sidebarCollapsed.network}
        <!-- collapsed -->
      {:else if app.networkLocations.length === 0}
        <div class="empty-hint">{$t("sidebar.noNetwork")}</div>
      {:else}
        {#each app.networkLocations as location (location.id)}
          {@const status = app.networkStatus[location.id] ?? (app.mountedNetworks[location.id] ? "connected" : null)}
          <div
            class="network-row"
            class:active={app.mountedNetworks[location.id] === currentPath()}
            class:offline={status === "offline"}
          >
            <button
              type="button"
              class="nav-item network-main"
              title={location.address}
              onclick={() => openNetwork(location)}
            >
              <Icon name={location.kind === "webdav" ? "globe" : "network"} size={16} />
              <span class="network-text">
                <span class="label">{location.name}</span>
                {#if status === "connecting"}
                  <span class="sub connecting">{$t("sidebar.connecting")}</span>
                {:else if status === "offline"}
                  <span class="sub offline">{$t("sidebar.offline")}</span>
                {:else if app.mountedNetworks[location.id]}
                  <span class="sub mounted">{$t("sidebar.mounted")}</span>
                {/if}
              </span>
            </button>
            <div class="network-actions">
              {#if status === "connecting"}
                <span class="spinner net-spinner"></span>
              {:else if status === "offline"}
                <button
                  type="button"
                  class="icon-btn tiny"
                  title={$t("sidebar.reconnect")}
                  aria-label={$t("sidebar.reconnect")}
                  onclick={() => void app.mountNetwork(location, true)}
                >
                  <Icon name="plug" size={14} />
                </button>
              {:else if app.mountedNetworks[location.id]}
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
    position: relative;
    flex: none;
    background: var(--bg-panel);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 160px;
    max-width: 520px;
  }

  .sidebar-resizer {
    position: absolute;
    top: 0;
    right: -4px;
    bottom: 0;
    width: 8px;
    cursor: col-resize;
    z-index: 10;
    touch-action: none;
  }

  .sidebar-resizer::after {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 3px;
    width: 2px;
    border-radius: 999px;
    background: transparent;
    transition: background var(--transition-fast);
  }

  .sidebar-resizer:hover::after,
  .sidebar-resizer:active::after {
    background: color-mix(in srgb, var(--accent) 60%, transparent);
  }

  :global(body.resizing-sidebar) {
    cursor: col-resize !important;
    user-select: none;
  }

  .sidebar-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    height: 38px;
    padding: 0 6px 0 14px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .sidebar-title {
    font-size: 12px;
    font-weight: 700;
    letter-spacing: 0.02em;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sidebar-collapse-btn {
    width: 28px;
    height: 28px;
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
    gap: 4px;
  }

  .section-toggle {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    margin: 0 0 4px;
    border-radius: var(--radius-sm);
    color: var(--text-faint);
    background: transparent;
    text-align: left;
    transition: background var(--transition-fast), color var(--transition-fast);
  }

  .section-toggle:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .section-toggle h3 {
    margin: 0;
    padding: 0;
  }

  .chevron {
    display: inline-flex;
    flex: none;
    transition: transform var(--transition-fast);
  }

  .chevron.collapsed {
    transform: rotate(-90deg);
  }

  .section-head .section-toggle {
    margin-bottom: 0;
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

  .sub.connecting {
    color: var(--accent);
  }

  .sub.offline {
    color: var(--danger);
  }

  .network-row.offline .network-main {
    opacity: 0.72;
  }

  .net-spinner {
    width: 12px;
    height: 12px;
    border-width: 1.5px;
    margin-right: 6px;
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
