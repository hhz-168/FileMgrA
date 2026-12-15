<script lang="ts">
  import { app } from "$lib/state/app.svelte";
  import Pane from "./Pane.svelte";
</script>

<div class="pane-grid layout-{app.layout}">
  {#each app.visiblePanes() as pane, index (pane.id)}
    <Pane {pane} {index} isActive={app.activePaneId === pane.id} />
  {/each}
</div>

<style>
  .pane-grid {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: grid;
    grid-auto-rows: minmax(0, 1fr);
    gap: 8px;
    padding: 8px;
    background: var(--bg);
  }

  .pane-grid.layout-1 {
    grid-template-columns: minmax(0, 1fr);
  }
  .pane-grid.layout-2v {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .pane-grid.layout-2h {
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: repeat(2, minmax(0, 1fr));
  }
  .pane-grid.layout-3v {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
  .pane-grid.layout-4v {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }
  .pane-grid.layout-4grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    grid-template-rows: repeat(2, minmax(0, 1fr));
  }
</style>
