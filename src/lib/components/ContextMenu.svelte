<script lang="ts">
  import { tick } from "svelte";
  import { app } from "$lib/state/app.svelte";
  import type { MenuItem } from "$lib/types";
  import Icon from "./Icon.svelte";

  let menuEl = $state<HTMLDivElement | null>(null);
  let openIndex = $state(-1);
  let activeIndex = $state(-1);
  let subIndex = $state(-1);
  let lastMenu: typeof app.contextMenu = null;

  // 換了一個新的右鍵選單時，清掉上一個選單留下的滑鼠／鍵盤焦點狀態
  $effect(() => {
    const menu = app.contextMenu;
    if (!menu) return;
    if (menu !== lastMenu) {
      lastMenu = menu;
      openIndex = -1;
      activeIndex = -1;
      subIndex = -1;
    }
    void tick().then(() => {
      if (app.contextMenu === menu) menuEl?.focus();
    });
  });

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

  function clampMenu(node: HTMLElement, menu: { x: number; y: number } | null) {
    function adjust() {
      if (!menu) return;
      const rect = node.getBoundingClientRect();
      const x = Math.max(4, Math.min(menu.x, window.innerWidth - rect.width - 4));
      const y = Math.max(4, Math.min(menu.y, window.innerHeight - rect.height - 4));
      node.style.left = `${x}px`;
      node.style.top = `${y}px`;
    }
    adjust();
    return { update: adjust };
  }

  function clampSubmenu(node: HTMLElement) {
    const parent = node.parentElement;
    if (!parent) return;
    const parentRect = parent.getBoundingClientRect();
    const rect = node.getBoundingClientRect();
    if (rect.right > window.innerWidth - 4) {
      node.style.left = "auto";
      node.style.right = "calc(100% + 4px)";
    }
    const maxTop = window.innerHeight - 4 - rect.height - parentRect.top;
    const minTop = 4 - parentRect.top;
    if (rect.bottom > window.innerHeight - 4 || rect.top < 4) {
      node.style.top = `${Math.max(minTop, Math.min(-5, maxTop))}px`;
    }
  }

  function enabledIndices(items: MenuItem[], skipDisabled = false): number[] {
    const out: number[] = [];
    items.forEach((item, index) => {
      if (item.type === "separator") return;
      if (skipDisabled && "disabled" in item && item.disabled) return;
      out.push(index);
    });
    return out;
  }

  function moveTopLevel(menu: NonNullable<typeof app.contextMenu>, delta: 1 | -1) {
    const indices = enabledIndices(menu.items);
    if (indices.length === 0) return;
    const at = indices.indexOf(activeIndex);
    const next = at === -1 ? (delta > 0 ? 0 : indices.length - 1) : (at + delta + indices.length) % indices.length;
    activeIndex = indices[next];
    openIndex = -1;
    subIndex = -1;
  }

  function moveSubmenu(items: MenuItem[], delta: 1 | -1) {
    const indices = enabledIndices(items, true);
    if (indices.length === 0) return;
    const at = indices.indexOf(subIndex);
    const next = at === -1 ? (delta > 0 ? 0 : indices.length - 1) : (at + delta + indices.length) % indices.length;
    subIndex = indices[next];
  }

  function openSubmenu(index: number, focusFirst = false) {
    openIndex = index;
    if (!focusFirst) {
      subIndex = -1;
      return;
    }
    const item = app.contextMenu?.items[index];
    if (item?.type === "submenu") {
      const indices = enabledIndices(item.items, true);
      subIndex = indices[0] ?? -1;
    } else {
      subIndex = -1;
    }
  }

  function handleMenuKeydown(event: KeyboardEvent) {
    const menu = app.contextMenu;
    if (!menu) return;
    const key = event.key;
    const current = menu.items[activeIndex];
    const submenuOpen = openIndex >= 0;
    const openItem = submenuOpen ? menu.items[openIndex] : null;

    if (key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (submenuOpen) {
        openIndex = -1;
        subIndex = -1;
      } else {
        close();
      }
      return;
    }
    if (key === "Tab") {
      event.preventDefault();
      return;
    }
    if (key === "ArrowDown" || key === "ArrowUp") {
      event.preventDefault();
      const delta = key === "ArrowDown" ? 1 : -1;
      if (submenuOpen && openItem?.type === "submenu") moveSubmenu(openItem.items, delta);
      else moveTopLevel(menu, delta);
      return;
    }
    if (key === "Home" || key === "End") {
      event.preventDefault();
      const indices = enabledIndices(menu.items);
      if (indices.length > 0) {
        activeIndex = key === "Home" ? indices[0] : indices[indices.length - 1];
        openIndex = -1;
        subIndex = -1;
      }
      return;
    }
    if (key === "ArrowRight") {
      if (current?.type === "submenu" && !submenuOpen) {
        event.preventDefault();
        openSubmenu(activeIndex, true);
      }
      return;
    }
    if (key === "ArrowLeft") {
      if (submenuOpen) {
        event.preventDefault();
        openIndex = -1;
        subIndex = -1;
      }
      return;
    }
    if (key === "Enter" || key === " ") {
      event.preventDefault();
      if (submenuOpen && openItem?.type === "submenu" && subIndex >= 0) {
        const sub = openItem.items[subIndex];
        if (sub && sub.type !== "separator" && sub.type !== "submenu") submenuRun(sub);
        return;
      }
      if (current?.type === "submenu") {
        openSubmenu(activeIndex, true);
        return;
      }
      if (current && current.type !== "separator") {
        run(current);
      }
    }
  }
</script>

<svelte:window onclick={close} oncontextmenu={close} onresize={close} />

{#if app.contextMenu}
  <div
    class="context-menu"
    role="menu"
    tabindex="-1"
    bind:this={menuEl}
    style="left: {app.contextMenu.x}px; top: {app.contextMenu.y}px"
    use:clampMenu={app.contextMenu}
    onclick={(event) => event.stopPropagation()}
    oncontextmenu={(event) => event.preventDefault()}
    onkeydown={(event) => {
      event.stopPropagation();
      handleMenuKeydown(event);
    }}
  >
    {#each app.contextMenu.items as item, index (index)}
      {#if item.type === "separator"}
        <div class="separator" role="separator"></div>
      {:else if item.type === "submenu"}
        <div
          class="menu-entry has-submenu"
          class:active={activeIndex === index}
          role="menuitem"
          tabindex="-1"
          aria-haspopup="menu"
          aria-expanded={openIndex === index}
          onmouseenter={() => {
            activeIndex = index;
            openSubmenu(index);
          }}
        >
          <span class="entry-main" class:disabled={item.disabled}>
            {#if item.icon}
              <Icon name={item.icon} size={15} />
            {/if}
            <span class="label">{item.label}</span>
            <span class="chevron"><Icon name="chevron-right" size={14} /></span>
          </span>
          {#if openIndex === index}
            <div class="submenu" role="menu" use:clampSubmenu>
              {#each item.items as sub, subIdx (subIdx)}
                {#if sub.type === "separator"}
                  <div class="separator" role="separator"></div>
                {:else if sub.type === "item" || sub.type === undefined}
                  <button
                    type="button"
                    class="menu-item"
                    class:active={subIndex === subIdx}
                    class:danger={"danger" in sub && sub.danger}
                    disabled={sub.disabled}
                    tabindex="-1"
                    role={sub.checked !== undefined ? "menuitemradio" : "menuitem"}
                    aria-checked={sub.checked !== undefined ? sub.checked : undefined}
                    onmouseenter={() => (subIndex = subIdx)}
                    onclick={() => submenuRun(sub)}
                  >
                    {#if sub.checked !== undefined}
                      <span class="check-mark" aria-hidden="true">
                        {#if sub.checked}<Icon name="check" size={14} />{/if}
                      </span>
                    {:else if sub.icon}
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
          class:active={activeIndex === index}
          class:danger={item.danger}
          disabled={item.disabled}
          tabindex="-1"
          role={item.checked !== undefined ? "menuitemradio" : "menuitem"}
          aria-checked={item.checked !== undefined ? item.checked : undefined}
          onmouseenter={() => {
            activeIndex = index;
            openIndex = -1;
            subIndex = -1;
          }}
          onclick={() => run(item)}
        >
          {#if item.checked !== undefined}
            <span class="check-mark" aria-hidden="true">
              {#if item.checked}<Icon name="check" size={14} />{/if}
            </span>
          {:else if item.icon}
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
    outline: none;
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
  .menu-item.active:not(:disabled),
  .menu-entry:hover .entry-main:not(.disabled),
  .menu-entry.active .entry-main:not(.disabled) {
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

  .check-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 15px;
    flex: none;
    color: var(--accent);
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
