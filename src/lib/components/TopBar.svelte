<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import type { LayoutPreset } from "$lib/types";
  import Icon from "./Icon.svelte";

  const layouts: { id: LayoutPreset; labelKey: string }[] = [
    { id: "1", labelKey: "toolbar.layout.1" },
    { id: "2v", labelKey: "toolbar.layout.2v" },
    { id: "2h", labelKey: "toolbar.layout.2h" },
    { id: "3v", labelKey: "toolbar.layout.3v" },
    { id: "4v", labelKey: "toolbar.layout.4v" },
    { id: "4grid", labelKey: "toolbar.layout.4grid" },
  ];
</script>

<header class="topbar">
  <div class="brand">
    <span class="brand-mark">
      <img src="/brand-icon.png" alt="" width="26" height="26" draggable="false" />
    </span>
    <span class="brand-name">{$t("app.name")}</span>
  </div>

  <div class="divider"></div>

  <button
    type="button"
    class="icon-btn"
    class:active={app.sidebarOpen}
    title="{$t("toolbar.sidebar")}"
    aria-label={$t("toolbar.sidebar")}
    onclick={() => app.toggleSidebar()}
  >
    <Icon name="sidebar" size={17} />
  </button>

  <div class="divider"></div>

  <div class="layout-group" role="group" aria-label={$t("toolbar.layoutLabel")}>
    {#each layouts as item (item.id)}
      <button
        type="button"
        class="layout-btn"
        class:active={app.layout === item.id}
        title={$t(item.labelKey)}
        aria-label={$t(item.labelKey)}
        aria-pressed={app.layout === item.id}
        onclick={() => void app.setLayout(item.id)}
      >
        <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
          {#if item.id === "1"}
            <rect x="2" y="3" width="12" height="10" rx="1.5" />
          {:else if item.id === "2v"}
            <rect x="1.5" y="3" width="6" height="10" rx="1.2" />
            <rect x="8.5" y="3" width="6" height="10" rx="1.2" />
          {:else if item.id === "2h"}
            <rect x="2" y="1.5" width="12" height="6" rx="1.2" />
            <rect x="2" y="8.5" width="12" height="6" rx="1.2" />
          {:else if item.id === "3v"}
            <rect x="1" y="3" width="4" height="10" rx="1" />
            <rect x="6" y="3" width="4" height="10" rx="1" />
            <rect x="11" y="3" width="4" height="10" rx="1" />
          {:else if item.id === "4v"}
            <rect x="0.8" y="3" width="3" height="10" rx="0.8" />
            <rect x="4.6" y="3" width="3" height="10" rx="0.8" />
            <rect x="8.4" y="3" width="3" height="10" rx="0.8" />
            <rect x="12.2" y="3" width="3" height="10" rx="0.8" />
          {:else}
            <rect x="1.5" y="1.5" width="6" height="6" rx="1.2" />
            <rect x="8.5" y="1.5" width="6" height="6" rx="1.2" />
            <rect x="1.5" y="8.5" width="6" height="6" rx="1.2" />
            <rect x="8.5" y="8.5" width="6" height="6" rx="1.2" />
          {/if}
        </svg>
      </button>
    {/each}
  </div>

  <div class="divider"></div>

  <button
    type="button"
    class="toggle-chip"
    class:active={app.showHidden}
    aria-pressed={app.showHidden}
    title={app.showHidden ? $t("toolbar.hideHidden") : $t("toolbar.showHidden")}
    onclick={() => app.toggleShowHidden()}
  >
    <Icon name={app.showHidden ? "eye" : "eye"} size={15} />
    <span>{$t("toolbar.showHidden")}</span>
  </button>

  <div class="divider"></div>

  <div class="layout-group" role="group" aria-label={$t("toolbar.viewLabel")}>
    <button
      type="button"
      class="layout-btn"
      class:active={app.viewMode === "list"}
      title={$t("toolbar.viewList")}
      aria-label={$t("toolbar.viewList")}
      aria-pressed={app.viewMode === "list"}
      onclick={() => app.setViewMode("list")}
    >
      <Icon name="list" size={16} />
    </button>
    <button
      type="button"
      class="layout-btn"
      class:active={app.viewMode === "grid"}
      title={$t("toolbar.viewGrid")}
      aria-label={$t("toolbar.viewGrid")}
      aria-pressed={app.viewMode === "grid"}
      onclick={() => app.setViewMode("grid")}
    >
      <Icon name="grid" size={15} />
    </button>
  </div>

  <div class="spacer"></div>

  <button
    type="button"
    class="icon-btn"
    title={$t("toolbar.undo")}
    aria-label={$t("toolbar.undo")}
    disabled={app.undoStack.length === 0}
    onclick={() => void app.undo()}
  >
    <Icon name="undo" size={17} />
  </button>
  <button
    type="button"
    class="icon-btn"
    title="{$t("toolbar.launchers")}"
    aria-label={$t("toolbar.launchers")}
    onclick={() => (app.dialog = { type: "launchers" })}
  >
    <Icon name="rocket" size={17} />
  </button>
  <button
    type="button"
    class="icon-btn"
    title="{$t("toolbar.shortcuts")}"
    aria-label={$t("toolbar.shortcuts")}
    onclick={() => (app.dialog = { type: "shortcuts" })}
  >
    <Icon name="keyboard" size={17} />
  </button>
  <button
    type="button"
    class="icon-btn"
    title="{$t("toolbar.settings")}"
    aria-label={$t("toolbar.settings")}
    onclick={() => (app.dialog = { type: "settings" })}
  >
    <Icon name="settings" size={17} />
  </button>
</header>

<style>
  .topbar {
    display: flex;
    align-items: center;
    gap: 6px;
    height: var(--topbar-height);
    padding: 0 10px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .brand {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 0 4px 0 2px;
  }

  .brand-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border-radius: 7px;
    overflow: hidden;
    box-shadow: 0 2px 6px rgba(47, 111, 236, 0.28);
  }

  .brand-mark img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .brand-name {
    font-size: 14px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }

  .divider {
    width: 1px;
    height: 20px;
    background: var(--border);
    margin: 0 4px;
    flex: none;
  }

  .spacer {
    flex: 1;
  }

  .layout-group {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    background: var(--bg-elevated);
    border-radius: var(--radius-sm);
  }

  .layout-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 26px;
    border-radius: 5px;
    color: var(--text-muted);
    transition:
      background var(--transition-fast),
      color var(--transition-fast);
  }

  .layout-btn svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.3;
  }

  .layout-btn:hover {
    color: var(--text);
    background: var(--bg-hover);
  }

  .layout-btn.active {
    background: var(--bg-panel);
    color: var(--accent);
    box-shadow: var(--shadow-sm);
  }

  .toggle-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    color: var(--text-muted);
    font-size: 12.5px;
    white-space: nowrap;
    transition:
      background var(--transition-fast),
      color var(--transition-fast);
  }

  .toggle-chip:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .toggle-chip.active {
    background: var(--accent-soft);
    color: var(--accent);
  }
</style>
