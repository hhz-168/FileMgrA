<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import Pane from "./Pane.svelte";
  import PreviewPanel from "./PreviewPanel.svelte";

  const PAD = 8;
  const GAP = 8;
  const MIN_FRACTION = 0.1;

  let wrapEl = $state<HTMLDivElement | null>(null);
  let width = $state(0);
  let height = $state(0);

  $effect(() => {
    const el = wrapEl;
    if (!el) return;
    const update = () => {
      width = el.clientWidth;
      height = el.clientHeight;
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  });

  const panes = $derived(app.visiblePanes());
  const sizing = $derived(app.getSizing(app.layout));
  const gridStyle = $derived(
    `grid-template-columns: ${sizing.cols.map((r) => `${r}fr`).join(" ")}; grid-template-rows: ${sizing.rows.map((r) => `${r}fr`).join(" ")};`
  );

  const colHandles = $derived.by(() => {
    if (sizing.cols.length < 2 || width <= 0) return [];
    const content = width - PAD * 2;
    const available = content - GAP * (sizing.cols.length - 1);
    if (available <= 0) return [];
    const total = sizing.cols.reduce((a, b) => a + b, 0);
    const list: { index: number; x: number }[] = [];
    let prefix = 0;
    for (let i = 0; i < sizing.cols.length - 1; i++) {
      prefix += sizing.cols[i] / total;
      const x = PAD + prefix * available + i * GAP + GAP / 2;
      list.push({ index: i, x });
    }
    return list;
  });

  const rowHandles = $derived.by(() => {
    if (sizing.rows.length < 2 || height <= 0) return [];
    const content = height - PAD * 2;
    const available = content - GAP * (sizing.rows.length - 1);
    if (available <= 0) return [];
    const total = sizing.rows.reduce((a, b) => a + b, 0);
    const list: { index: number; y: number }[] = [];
    let prefix = 0;
    for (let i = 0; i < sizing.rows.length - 1; i++) {
      prefix += sizing.rows[i] / total;
      const y = PAD + prefix * available + i * GAP + GAP / 2;
      list.push({ index: i, y });
    }
    return list;
  });

  function startDrag(event: PointerEvent, axis: "col" | "row", index: number) {
    if (!wrapEl) return;
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const layout = app.layout;
    const current = app.getSizing(layout);
    const rect = wrapEl.getBoundingClientRect();
    const values = axis === "col" ? current.cols : current.rows;
    const total = values.reduce((a, b) => a + b, 0) || 1;
    const norm = values.map((value) => value / total);
    const count = norm.length;
    const content = (axis === "col" ? rect.width : rect.height) - PAD * 2;
    const available = content - GAP * (count - 1);
    if (available <= 0) return;
    const origin = axis === "col" ? rect.left : rect.top;
    const prefixBefore = norm.slice(0, index).reduce((a, b) => a + b, 0);
    const pair = norm[index] + norm[index + 1];

    const onMove = (ev: PointerEvent) => {
      const pos = (axis === "col" ? ev.clientX : ev.clientY) - origin;
      const rel = (pos - PAD - index * GAP) / available;
      let first = rel - prefixBefore;
      first = Math.max(MIN_FRACTION, Math.min(pair - MIN_FRACTION, first));
      const next = [...norm];
      next[index] = first;
      next[index + 1] = pair - first;
      if (axis === "col") {
        app.setSizing(layout, { cols: next, rows: current.rows });
      } else {
        app.setSizing(layout, { cols: current.cols, rows: next });
      }
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      document.body.classList.remove("resizing-col", "resizing-row");
    };
    document.body.classList.add(axis === "col" ? "resizing-col" : "resizing-row");
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }
</script>

<div class="pane-grid-wrap" bind:this={wrapEl}>
  <div class="pane-grid" style={gridStyle}>
    {#each panes as pane, index (pane.id)}
      <Pane {pane} {index} isActive={app.activePaneId === pane.id} />
    {/each}
  </div>

  {#each colHandles as handle (handle.index)}
    <div
      class="splitter vertical"
      style="left: {handle.x - 5}px; top: {PAD}px; height: {Math.max(0, height - PAD * 2)}px"
      role="separator"
      aria-orientation="vertical"
      aria-label={$t("toolbar.resizeColumns")}
      onpointerdown={(event) => startDrag(event, "col", handle.index)}
      ondblclick={() => app.resetSizing(app.layout)}
    >
      <span class="splitter-bar"></span>
    </div>
  {/each}

  {#each rowHandles as handle (handle.index)}
    <div
      class="splitter horizontal"
      style="top: {handle.y - 5}px; left: {PAD}px; width: {Math.max(0, width - PAD * 2)}px"
      role="separator"
      aria-orientation="horizontal"
      aria-label={$t("toolbar.resizeRows")}
      onpointerdown={(event) => startDrag(event, "row", handle.index)}
      ondblclick={() => app.resetSizing(app.layout)}
    >
      <span class="splitter-bar"></span>
    </div>
  {/each}

  <PreviewPanel />
</div>

<style>
  .pane-grid-wrap {
    position: relative;
    display: flex;
    flex: 1;
    min-width: 0;
    min-height: 0;
    background: var(--bg);
  }

  .pane-grid {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: grid;
    gap: 8px;
    padding: 8px;
    background: var(--bg);
  }

  .splitter {
    position: absolute;
    z-index: 20;
    display: flex;
    align-items: center;
    justify-content: center;
    touch-action: none;
  }

  .splitter.vertical {
    width: 10px;
    cursor: col-resize;
  }

  .splitter.horizontal {
    height: 10px;
    cursor: row-resize;
  }

  .splitter-bar {
    background: transparent;
    border-radius: 999px;
    transition: background var(--transition-fast);
  }

  .splitter.vertical .splitter-bar {
    width: 3px;
    height: 100%;
  }

  .splitter.horizontal .splitter-bar {
    height: 3px;
    width: 100%;
  }

  .splitter:hover .splitter-bar,
  .splitter:active .splitter-bar {
    background: color-mix(in srgb, var(--accent) 60%, transparent);
  }

  :global(body.resizing-col) {
    cursor: col-resize !important;
    user-select: none;
  }

  :global(body.resizing-row) {
    cursor: row-resize !important;
    user-select: none;
  }
</style>
