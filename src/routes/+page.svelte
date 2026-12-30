<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import ContextMenu from "$lib/components/ContextMenu.svelte";
  import Dialogs from "$lib/components/Dialogs.svelte";
  import Icon from "$lib/components/Icon.svelte";
  import PaneGrid from "$lib/components/PaneGrid.svelte";
  import ProgressPanel from "$lib/components/ProgressPanel.svelte";
  import ShellPanel from "$lib/components/ShellPanel.svelte";
  import Sidebar from "$lib/components/Sidebar.svelte";
  import SidebarRail from "$lib/components/SidebarRail.svelte";
  import StatusBar from "$lib/components/StatusBar.svelte";
  import ToastStack from "$lib/components/ToastStack.svelte";
  import TopBar from "$lib/components/TopBar.svelte";

  function isEditable(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    const tag = target.tagName;
    return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
  }

  /// 焦點在按鈕、連結等互動元件上時，單鍵快捷鍵（Space、Delete、F2…）應交給該元件處理
  function isInteractiveControl(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (isEditable(target)) return true;
    return Boolean(
      target.closest(
        "button, a[href], summary, [role='button'], [role='tab'], [role='menuitem'], [role='option'], [role='checkbox'], [role='radio']"
      )
    );
  }

  function focusFilter() {
    const input = document.querySelector<HTMLInputElement>(".pane.active .filter-input");
    if (input) {
      input.focus();
      input.select();
    }
  }

  function handleGlobalKeydown(event: KeyboardEvent) {
    if (app.dialog) return;
    // Ctrl+` 開關 shell panel（VS Code 式；焦點在終端機內也要能關）
    if ((event.ctrlKey || event.metaKey) && event.key === "`") {
      event.preventDefault();
      app.toggleShellPanel();
      return;
    }
    if (event.key === "Escape") {
      if (app.contextMenu) {
        app.closeContextMenu();
        event.preventDefault();
        return;
      }
      if (app.editingAddress) {
        app.setEditingAddress(false);
        event.preventDefault();
        return;
      }
      return;
    }
    if (event.defaultPrevented) return;
    if (isEditable(event.target)) return;

    const mod = event.metaKey || event.ctrlKey;
    const key = event.key;
    if (!mod && !event.altKey && isInteractiveControl(event.target)) return;
    const lower = key.toLowerCase();
    const paneId = app.activePaneId;
    const tab = app.getActiveTab();

    if (event.altKey && key === "ArrowUp") {
      event.preventDefault();
      if (tab) app.goUp(tab);
      return;
    }
    if (event.altKey && key === "ArrowLeft") {
      event.preventDefault();
      if (tab) void app.goHistory(tab, -1);
      return;
    }
    if (event.altKey && key === "ArrowRight") {
      event.preventDefault();
      if (tab) void app.goHistory(tab, 1);
      return;
    }

    if (mod) {
      if (key === "Tab") {
        event.preventDefault();
        if (tab) app.cycleTab(paneId, event.shiftKey ? -1 : 1);
        return;
      }
      if (event.shiftKey) {
        if (lower === "n") {
          event.preventDefault();
          void app.newFolder(paneId);
        }
        return;
      }
      if (event.altKey) return;
      switch (lower) {
        case "l":
          event.preventDefault();
          app.startEditAddress();
          return;
        case "t":
          event.preventDefault();
          void app.newTab(paneId);
          return;
        case "w":
          event.preventDefault();
          if (tab) app.closeTab(paneId, tab.id);
          return;
        case "z":
          event.preventDefault();
          void app.undo();
          return;
        case "c":
          if (tab && tab.selection.length > 0) {
            event.preventDefault();
            app.setClipboard("copy", tab.selection);
          }
          return;
        case "x":
          if (tab && tab.selection.length > 0) {
            event.preventDefault();
            app.setClipboard("cut", tab.selection);
          }
          return;
        case "v":
          event.preventDefault();
          void app.paste(paneId);
          return;
        case "a":
          event.preventDefault();
          app.selectAll(paneId);
          return;
        case "f":
          event.preventDefault();
          focusFilter();
          return;
        case "i": {
          const target = app.getActionTargets();
          if (target && target.entries.length > 0) {
            event.preventDefault();
            app.openProperties(target.entries.map((entry) => entry.path));
          } else if (tab) {
            event.preventDefault();
            app.openProperties(tab.path);
          }
          return;
        }
        case "1":
        case "2":
        case "3":
        case "4": {
          event.preventDefault();
          const index = Number(key) - 1;
          const pane = app.visiblePanes()[index];
          if (pane) app.activatePane(pane.id);
          return;
        }
      }
      return;
    }

    if (key === "F2") {
      const target = app.getActionTargets();
      if (tab && target && target.entries.length === 1) {
        event.preventDefault();
        void app.renameEntry(tab, target.entries[0]);
      }
      return;
    }
    if (key === "F5") {
      event.preventDefault();
      if (tab) void app.refreshTab(tab);
      return;
    }
    if (key === "Delete") {
      const target = app.getActionTargets();
      if (tab && target && target.entries.length > 0) {
        event.preventDefault();
        void app.deleteEntries(
          tab,
          target.entries.map((entry) => entry.path),
          event.shiftKey
        );
      }
      return;
    }
    if (key === " ") {
      const target = app.getActionTargets();
      if (target && target.entries.length === 1 && !target.entries[0].isDir) {
        event.preventDefault();
        app.dialog = {
          type: "preview",
          path: target.entries[0].path,
          name: target.entries[0].name,
        };
      }
    }
  }

  onMount(() => {
    window.addEventListener("keydown", handleGlobalKeydown);
    void app.init();
  });

  onDestroy(() => {
    window.removeEventListener("keydown", handleGlobalKeydown);
    app.dispose();
  });
</script>

{#if app.ready}
  <div class="app-shell">
    <TopBar />
    <div class="app-body">
      {#if app.sidebarOpen}
        <Sidebar />
      {:else}
        <SidebarRail />
      {/if}
      <PaneGrid />
    </div>
    <ShellPanel />
    <StatusBar />
    <ContextMenu />
    <Dialogs />
    <ToastStack />
    <ProgressPanel />
    {#if app.dragGhost}
      <div
        class="drag-ghost"
        class:copy={app.dragGhost.mode === "copy"}
        class:muted={app.dragGhost.mode === "none"}
        style="left: {app.dragGhost.x + 14}px; top: {app.dragGhost.y + 14}px"
      >
        {#if app.dragGhost.mode !== "none"}
          <Icon name={app.dragGhost.mode === "copy" ? "copy" : "cut"} size={14} />
        {/if}
        <span>{app.dragGhost.label}</span>
      </div>
    {/if}
  </div>
{:else}
  <div class="splash">
    <span class="splash-logo">
      <img src="/brand-icon.png" alt="" width="64" height="64" draggable="false" />
    </span>
    <div class="splash-text">
      <strong>FileMgrA</strong>
      <span class="splash-sub">{$t("app.tagline")}</span>
    </div>
    <span class="spinner"></span>
  </div>
{/if}

<style>
  .app-shell {
    display: flex;
    flex-direction: column;
    height: 100vh;
    width: 100vw;
    overflow: hidden;
  }

  .app-body {
    display: flex;
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
  }

  .splash {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    height: 100vh;
    background: var(--bg);
    color: var(--text);
  }

  .splash-logo {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 64px;
    height: 64px;
    border-radius: 18px;
    overflow: hidden;
    box-shadow: 0 10px 28px rgba(47, 111, 236, 0.35);
  }

  .splash-logo img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .drag-ghost {
    position: fixed;
    z-index: 2000;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 280px;
    padding: 5px 10px;
    border: 1px solid var(--border-strong);
    border-radius: 999px;
    background: var(--bg-panel);
    color: var(--text);
    box-shadow: var(--shadow-md);
    font-size: 12px;
    pointer-events: none;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .drag-ghost.copy {
    border-color: color-mix(in srgb, var(--accent) 50%, var(--border));
    color: var(--accent);
  }

  .drag-ghost.muted {
    opacity: 0.75;
    color: var(--text-muted);
  }

  .splash-text {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
  }

  .splash-text strong {
    font-size: 20px;
    letter-spacing: -0.02em;
  }

  .splash-sub {
    color: var(--text-muted);
    font-size: 12.5px;
  }
</style>
