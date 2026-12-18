<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "svelte-i18n";
  import type { XlsxRequest, XlsxResponse, XlsxSheetInfo } from "$lib/preview/xlsx.worker";
  import { handleZoomWheel } from "$lib/preview/zoom";
  import ZoomBar from "./ZoomBar.svelte";

  let {
    bytes,
    onError,
  }: { bytes: Uint8Array<ArrayBuffer>; onError: (err: unknown) => void } = $props();

  const PAGE_ROWS = 200;
  const MAX_COLS = 100;

  let sheets = $state<XlsxSheetInfo[]>([]);
  let activeSheet = $state("");
  let pageIndex = $state(0);
  let rows = $state<string[][]>([]);
  let startRow = $state(0);
  let startCol = $state(0);
  let busy = $state(true);
  let zoom = $state(1);
  let tableWrap = $state<HTMLDivElement | null>(null);

  $effect(() => {
    const el = tableWrap;
    if (!el) return;
    const onWheel = (event: WheelEvent) => {
      handleZoomWheel(event, zoom, (value) => (zoom = value));
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  });

  const current = $derived(sheets.find((s) => s.name === activeSheet) ?? null);
  const pageCount = $derived(current ? Math.max(1, Math.ceil(current.rows / PAGE_ROWS)) : 1);
  const shownCols = $derived(current ? Math.min(current.cols, MAX_COLS) : 0);

  let request: ((msg: XlsxRequest) => Promise<XlsxResponse>) | null = null;
  let pageSeq = 0;

  function columnLabel(index: number): string {
    let n = index + 1;
    let label = "";
    while (n > 0) {
      const rem = (n - 1) % 26;
      label = String.fromCharCode(65 + rem) + label;
      n = Math.floor((n - 1) / 26);
    }
    return label;
  }

  async function loadPage(sheet: string, index: number) {
    if (!request) return;
    const seq = ++pageSeq;
    activeSheet = sheet;
    pageIndex = index;
    busy = true;
    try {
      const res = await request({
        id: 0,
        type: "page",
        sheet,
        start: index * PAGE_ROWS,
        count: PAGE_ROWS,
        maxCols: MAX_COLS,
      });
      if (seq !== pageSeq) return;
      if (!res.ok) throw new Error(res.error);
      if (res.type !== "page") return;
      rows = res.rows;
      startRow = res.startRow;
      startCol = res.startCol;
    } catch (err) {
      if (seq === pageSeq) onError(err);
    } finally {
      if (seq === pageSeq) busy = false;
    }
  }

  onMount(() => {
    const worker = new Worker(new URL("../../preview/xlsx.worker.ts", import.meta.url), {
      type: "module",
    });
    const waiting = new Map<
      number,
      { resolve: (res: XlsxResponse) => void; reject: (err: Error) => void }
    >();
    let nextId = 1;
    let disposed = false;
    // worker 一旦崩潰就無法再回應，之後的請求要立即失敗而不是永遠 pending
    let deadError: Error | null = null;

    const rejectAll = (err: Error) => {
      for (const pending of waiting.values()) pending.reject(err);
      waiting.clear();
    };

    worker.onmessage = (event: MessageEvent<XlsxResponse>) => {
      const pending = waiting.get(event.data.id);
      waiting.delete(event.data.id);
      pending?.resolve(event.data);
    };
    worker.onerror = (event) => {
      deadError = new Error(event.message || "xlsx worker error");
      worker.terminate();
      if (!disposed) rejectAll(deadError);
    };

    request = (msg) => {
      if (deadError) return Promise.reject(deadError);
      return new Promise<XlsxResponse>((resolve, reject) => {
        const id = nextId++;
        waiting.set(id, { resolve, reject });
        // 不轉移 buffer，保留 DocumentPreview 持有的 bytes 以免被 detach
        worker.postMessage({ ...msg, id });
      });
    };

    (async () => {
      try {
        const res = await request!({ id: 0, type: "open", buffer: bytes.buffer });
        if (disposed) return;
        if (!res.ok) throw new Error(res.error);
        if (res.type !== "open") return;
        sheets = res.sheets;
        if (res.sheets.length > 0) await loadPage(res.sheets[0].name, 0);
        else busy = false;
      } catch (err) {
        if (!disposed) onError(err);
      }
    })();

    return () => {
      disposed = true;
      request = null;
      waiting.clear();
      worker.terminate();
    };
  });
</script>

<ZoomBar bind:zoom resetTitle={$t("dialog.previewZoomReset")} />
<div class="xlsx-wrap">
  {#if sheets.length > 1}
    <div class="sheet-tabs" role="tablist">
      {#each sheets as sheet (sheet.name)}
        <button
          type="button"
          role="tab"
          class="sheet-tab"
          class:active={activeSheet === sheet.name}
          aria-selected={activeSheet === sheet.name}
          onclick={() => loadPage(sheet.name, 0)}
        >
          {sheet.name}
        </button>
      {/each}
    </div>
  {/if}
  <div class="xlsx-table-wrap" bind:this={tableWrap}>
    {#if busy && rows.length === 0}
      <div class="xlsx-state">
        <span class="spinner"></span>
        <span>{$t("dialog.previewLoading")}</span>
      </div>
    {:else if rows.length === 0}
      <div class="xlsx-state">—</div>
    {:else}
      <table class="xlsx-table" class:dim={busy} style:zoom>
        <thead>
          <tr>
            <th class="corner"></th>
            {#each rows[0] as _, cIdx}
              <th>{columnLabel(startCol + cIdx)}</th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each rows as row, rIdx}
            <tr>
              <th class="row-num">{startRow + rIdx + 1}</th>
              {#each row as cell}
                <td title={cell.length > 40 ? cell : undefined}>{cell}</td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
  {#if current && current.rows > 0}
    <div class="xlsx-foot">
      <span class="xlsx-info">
        {$t("dialog.previewRowsRange", {
          values: {
            start: startRow + 1,
            end: startRow + rows.length,
            total: current.rows,
          },
        })}
        {#if current.cols > shownCols}
          · {$t("dialog.previewColsLimited", { values: { total: current.cols, shown: shownCols } })}
        {/if}
      </span>
      {#if pageCount > 1}
        <button
          type="button"
          class="btn page-btn"
          disabled={busy || pageIndex === 0}
          onclick={() => loadPage(activeSheet, pageIndex - 1)}
        >
          {$t("dialog.previewPrev")}
        </button>
        <span>{$t("dialog.previewPageOf", { values: { current: pageIndex + 1, total: pageCount } })}</span>
        <button
          type="button"
          class="btn page-btn"
          disabled={busy || pageIndex >= pageCount - 1}
          onclick={() => loadPage(activeSheet, pageIndex + 1)}
        >
          {$t("dialog.previewNext")}
        </button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .xlsx-wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .sheet-tabs {
    display: flex;
    gap: 4px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
    overflow-x: auto;
    flex: none;
    background: var(--bg-panel);
  }

  .sheet-tab {
    border: 1px solid var(--border);
    background: var(--bg-elevated);
    color: var(--text);
    border-radius: var(--radius);
    padding: 3px 9px;
    font-size: 11.5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .sheet-tab.active {
    background: var(--accent);
    border-color: var(--accent);
    color: #ffffff;
  }

  .xlsx-table-wrap {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .xlsx-state {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 120px;
    color: var(--text-faint);
    font-size: 12.5px;
  }

  .xlsx-table {
    border-collapse: collapse;
    font-size: 11.5px;
    width: max-content;
    min-width: 100%;
    color: var(--text);
  }

  .xlsx-table.dim {
    opacity: 0.55;
  }

  .xlsx-table td,
  .xlsx-table th {
    border: 1px solid var(--border);
    padding: 4px 8px;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .xlsx-table td {
    user-select: text;
  }

  .xlsx-table thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--bg-panel);
    color: var(--text-faint);
    font-weight: 500;
  }

  .xlsx-table th.row-num,
  .xlsx-table th.corner {
    position: sticky;
    left: 0;
    background: var(--bg-panel);
    color: var(--text-faint);
    font-weight: 500;
    text-align: right;
    min-width: 34px;
    user-select: none;
  }

  .xlsx-table thead th.corner {
    z-index: 2;
  }

  .xlsx-foot {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 5px 8px;
    border-top: 1px solid var(--border);
    background: var(--bg-panel);
    font-size: 11px;
    color: var(--text-faint);
    flex: none;
  }

  .xlsx-info {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .page-btn {
    height: auto;
    min-height: 0;
    padding: 2px 8px;
    font-size: 11px;
  }
</style>
