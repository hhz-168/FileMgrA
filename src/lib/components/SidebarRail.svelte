<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import type { SystemDirs } from "$lib/types";
  import { COMPUTER_PATH, isWindowsOs } from "$lib/utils";
  import Icon from "./Icon.svelte";

  const quickDefs: {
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

  const quickPlaces = $derived(
    quickDefs
      .map((def) => ({
        ...def,
        path: app.systemDirs?.[def.key],
      }))
      .filter((item): item is typeof item & { path: string } => Boolean(item.path))
  );

  function currentPath(): string {
    return app.getActiveTab()?.path ?? "";
  }

  function openInActivePane(path: string) {
    const tab = app.getActiveTab();
    if (tab) void app.navigate(tab, path);
  }
</script>

<aside class="sidebar-rail" aria-label={$t("sidebar.navigation")}>
  <button
    type="button"
    class="rail-btn rail-expand"
    title={$t("sidebar.expand")}
    aria-label={$t("sidebar.expand")}
    onclick={() => app.toggleSidebar()}
  >
    <Icon name="sidebar" size={17} />
  </button>

  {#if quickPlaces.length > 0}
    <div class="rail-sep"></div>
    {#each quickPlaces as place (place.key)}
      <button
        type="button"
        class="rail-btn"
        class:active={currentPath() === place.path}
        title={$t(place.labelKey)}
        aria-label={$t(place.labelKey)}
        onclick={() => openInActivePane(place.path)}
      >
        <Icon name={place.icon} size={16} />
      </button>
    {/each}
  {/if}

  {#if isWindowsOs() || app.drives.length > 0}
    <div class="rail-sep"></div>
    {#if isWindowsOs()}
      <button
        type="button"
        class="rail-btn"
        class:active={currentPath() === COMPUTER_PATH}
        title={$t("sidebar.computer")}
        aria-label={$t("sidebar.computer")}
        onclick={() => openInActivePane(COMPUTER_PATH)}
      >
        <Icon name="computer" size={16} />
      </button>
    {/if}
    {#each app.drives as drive (drive.path)}
      <button
        type="button"
        class="rail-btn"
        class:active={currentPath() === drive.path}
        title={app.driveLabel(drive)}
        aria-label={app.driveLabel(drive)}
        onclick={() => openInActivePane(drive.path)}
      >
        <Icon name="hard-drive" size={16} />
      </button>
    {/each}
  {/if}
</aside>

<style>
  .sidebar-rail {
    width: 42px;
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    padding: 7px 5px;
    background: var(--bg-panel);
    border-right: 1px solid var(--border);
    overflow-y: auto;
  }

  .rail-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: var(--radius-sm);
    color: var(--text-muted);
    transition:
      background var(--transition-fast),
      color var(--transition-fast);
  }

  .rail-btn:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .rail-btn.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .rail-expand {
    color: var(--text-faint);
  }

  .rail-sep {
    width: 20px;
    height: 1px;
    margin: 5px 0;
    background: var(--border);
    flex: none;
  }
</style>
