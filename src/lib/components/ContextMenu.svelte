<script lang="ts">
  import { app } from "$lib/state/app.svelte";
  import type { MenuItem } from "$lib/types";
  import Icon from "./Icon.svelte";

  let openIndex = $state(-1);

  function close() {
    app.closeContextMenu();
  }

  function run(item: MenuItem & { type?: "item" }) {
    if (item.disabled) return;
    app.closeContextMenu();
    item.action();
  }

  function submenuRun(item: MenuItem & { type?: "item" }) {
    if (item.disabled) return;
    app.closeContextMenu();
    item.action();
  }

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.stopPropagation();
      close();
    }
  }
</script>

<svelte:window onclick={close} oncontextmenu={close} onkeydown={handleKeydown} onresize={close} />

{#if app.contextMenu}
  <div
    class="context-menu"
    role="menu"
    tabindex="-1"
    style="left: {app.contextMenu.x}px; top: {app.contextMenu.y}px"
    onclick={(event) => event.stopPropagation()}
    oncontextmenu={(event) => event.preventDefault()}
    onkeydown={(event) => event.stopPropagation()}
  >
    {#each app.contextMenu.items as item, index (index)}
      {#if item.type === "separator"}
        <div class="separator" role="separator"></div>
      {:else if item.type === "submenu"}
        <div
          class="menu-entry has-submenu"
          role="menuitem"
          tabindex="-1"
          aria-haspopup="menu"
          onmouseenter={() => (openIndex = index)}
        >
          <span class="entry-main" class:disabled={item.disabled}>
            {#if item.icon}
              <Icon name={item.icon} size={15} />
            {/if}
            <span class="label">{item.label}</span>
            <span class="chevron"><Icon name="chevron-right" size={14} /></span>
          </span>
          {#if openIndex === index}
            <div class="submenu" role="menu">
              {#each item.items as sub, subIndex (subIndex)}
                {#if sub.type === "separator"}
                  <div class="separator"></div>
                {:else if sub.type === "item" || sub.type === undefined}
                  <button
                    type="button"
                    class="menu-item"
                    class:danger={"danger" in sub && sub.danger}
                    disabled={sub.disabled}
                    role="menuitem"
                    onclick={() => submenuRun(sub)}
                  >
                    {#if sub.icon}
                      <Icon name={sub.icon} size={15} />
                    {/if}
                    <span class="label">{sub.label}</span>
                    {#if sub.shortcut}
                      <span class="shortcut">{sub.shortcut}</span>
                    {/if}
                  </button>
                {/if}
              {/each}
            </div>
          {/if}
        </div>
      {:else}
        <button
          type="button"
          class="menu-item"
          class:danger={item.danger}
          disabled={item.disabled}
          role="menuitem"
          onmouseenter={() => (openIndex = -1)}
          onclick={() => run(item)}
        >
          {#if item.icon}
            <Icon name={item.icon} size={15} />
          {/if}
          <span class="label">{item.label}</span>
          {#if item.shortcut}
            <span class="shortcut">{item.shortcut}</span>
          {/if}
        </button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .context-menu {
    position: fixed;
    z-index: 900;
    min-width: 230px;
    max-width: 320px;
    padding: 5px;
    background: var(--bg-panel);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    box-shadow: var(--shadow-md);
    animation: menu-in 100ms ease;
  }

  .menu-item,
  .entry-main {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    height: 30px;
    padding: 0 9px;
    border-radius: var(--radius-sm);
    color: var(--text);
    font-size: 13px;
    text-align: left;
    white-space: nowrap;
  }

  .menu-item:hover:not(:disabled),
  .menu-entry:hover .entry-main:not(.disabled) {
    background: var(--bg-hover);
  }

  .menu-item.danger {
    color: var(--danger);
  }

  .menu-item:disabled,
  .entry-main.disabled {
    opacity: 0.4;
    cursor: default;
  }

  .label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .shortcut {
    color: var(--text-faint);
    font-size: 11.5px;
    margin-left: 16px;
  }

  .chevron {
    color: var(--text-faint);
  }

  .has-submenu {
    position: relative;
  }

  .submenu {
    position: absolute;
    left: calc(100% + 4px);
    top: -5px;
    min-width: 200px;
    padding: 5px;
    background: var(--bg-panel);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    box-shadow: var(--shadow-md);
    animation: menu-in 100ms ease;
  }

  .separator {
    height: 1px;
    margin: 4px 6px;
    background: var(--border);
  }

  @keyframes menu-in {
    from {
      opacity: 0;
      transform: translateY(-3px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }
</style>
