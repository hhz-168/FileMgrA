<script lang="ts">
  import { t } from "svelte-i18n";
  import { app, modKeyLabel } from "$lib/state/app.svelte";
  import Modal from "../Modal.svelte";

  const mod = modKeyLabel();

  const groups = [
    {
      titleKey: "shortcuts.nav",
      items: [
        { keys: ["Alt", "↑"], labelKey: "shortcuts.up" },
        { keys: ["Alt", "←"], labelKey: "shortcuts.back" },
        { keys: ["Alt", "→"], labelKey: "shortcuts.forward" },
        { keys: ["F5"], labelKey: "shortcuts.refresh" },
        { keys: [`${mod}L`], labelKey: "shortcuts.editAddress" },
        { keys: ["Backspace"], labelKey: "shortcuts.up" },
      ],
    },
    {
      titleKey: "shortcuts.selection",
      items: [
        { keys: [`${mod}A`], labelKey: "shortcuts.selectAll" },
        { keys: ["Enter"], labelKey: "shortcuts.open" },
        { keys: ["Space"], labelKey: "shortcuts.preview" },
        { keys: ["Home", "End"], labelKey: "shortcuts.selection" },
        { keys: ["PgUp", "PgDn"], labelKey: "shortcuts.page" },
        { keys: ["A–Z"], labelKey: "shortcuts.typeAhead" },
      ],
    },
    {
      titleKey: "shortcuts.operations",
      items: [
        { keys: [`${mod}C`], labelKey: "shortcuts.copy" },
        { keys: [`${mod}X`], labelKey: "shortcuts.cut" },
        { keys: [`${mod}V`], labelKey: "shortcuts.paste" },
        { keys: ["F2"], labelKey: "shortcuts.rename" },
        { keys: ["Delete"], labelKey: "shortcuts.delete" },
        { keys: ["Shift", "Delete"], labelKey: "shortcuts.deletePermanent" },
        { keys: [`${mod}Shift`, "N"], labelKey: "shortcuts.newFolder" },
        { keys: [`${mod}Z`], labelKey: "shortcuts.undo" },
        { keys: [`${mod}I`], labelKey: "shortcuts.properties" },
      ],
    },
    {
      titleKey: "shortcuts.tabs",
      items: [
        { keys: [`${mod}T`], labelKey: "shortcuts.newTab" },
        { keys: [`${mod}W`], labelKey: "shortcuts.closeTab" },
        { keys: [`${mod}Tab`], labelKey: "shortcuts.nextTab" },
        { keys: [`${mod}Shift`, "Tab"], labelKey: "shortcuts.prevTab" },
        { keys: [`${mod}1–4`], labelKey: "shortcuts.focusPane" },
      ],
    },
    {
      titleKey: "shortcuts.other",
      items: [
        { keys: [`${mod}F`], labelKey: "shortcuts.filter" },
        { keys: ["Esc"], labelKey: "common.close" },
      ],
    },
  ];
</script>

<Modal title={$t("dialog.shortcutsTitle")} onClose={() => app.closeDialog()} width="620px">
  <div class="groups">
    {#each groups as group (group.titleKey)}
      <section>
        <h3>{$t(group.titleKey)}</h3>
        <div class="rows">
          {#each group.items as item (item.labelKey + item.keys.join())}
            <div class="row">
              <span class="label">{$t(item.labelKey)}</span>
              <span class="keys">
                {#each item.keys as key (key)}
                  <kbd>{key}</kbd>
                {/each}
              </span>
            </div>
          {/each}
        </div>
      </section>
    {/each}
  </div>
  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .groups {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 14px 20px;
  }

  section h3 {
    margin: 0 0 6px;
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-height: 26px;
    font-size: 12.5px;
  }

  .label {
    color: var(--text-muted);
  }

  .keys {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  kbd {
    display: inline-flex;
    align-items: center;
    height: 21px;
    padding: 0 6px;
    border: 1px solid var(--border-strong);
    border-bottom-width: 2px;
    border-radius: 5px;
    background: var(--bg-elevated);
    font-family: var(--font-sans);
    font-size: 11px;
    color: var(--text);
    white-space: nowrap;
  }

  @media (max-width: 560px) {
    .groups {
      grid-template-columns: 1fr;
    }
  }
</style>
