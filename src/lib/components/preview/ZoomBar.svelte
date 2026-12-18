<script lang="ts">
  import type { Snippet } from "svelte";
  import { t } from "svelte-i18n";
  import { stepZoom, ZOOM_MAX, ZOOM_MIN } from "$lib/preview/zoom";
  import Icon from "../Icon.svelte";

  let {
    zoom = $bindable(1),
    info,
    resetTitle,
    fitMode = false,
  }: { zoom: number; info?: Snippet; resetTitle?: string; fitMode?: boolean } = $props();

  const resetLabel = $derived(resetTitle ?? $t("dialog.previewZoomFit"));
  const valueLabel = $derived(
    fitMode && zoom === 1 ? $t("dialog.previewZoomFitShort") : `${Math.round(zoom * 100)}%`
  );
  const modKey = /mac/i.test(navigator.platform) ? "⌘" : "Ctrl";
  const zoomOutLabel = $derived($t("dialog.previewZoomOut", { values: { mod: modKey } }));
  const zoomInLabel = $derived($t("dialog.previewZoomIn", { values: { mod: modKey } }));
</script>

<div class="zoom-bar">
  <span class="zoom-info">{@render info?.()}</span>
  <button
    type="button"
    class="icon-btn tiny"
    title={zoomOutLabel}
    aria-label={zoomOutLabel}
    disabled={zoom <= ZOOM_MIN}
    onclick={() => (zoom = stepZoom(zoom, -1))}
  >
    <Icon name="zoom-out" size={13} />
  </button>
  <button
    type="button"
    class="zoom-value"
    title={resetLabel}
    onclick={() => (zoom = 1)}
  >
    {valueLabel}
  </button>
  <button
    type="button"
    class="icon-btn tiny"
    title={zoomInLabel}
    aria-label={zoomInLabel}
    disabled={zoom >= ZOOM_MAX}
    onclick={() => (zoom = stepZoom(zoom, 1))}
  >
    <Icon name="zoom-in" size={13} />
  </button>
  <button
    type="button"
    class="icon-btn tiny"
    title={resetLabel}
    aria-label={resetLabel}
    disabled={zoom === 1}
    onclick={() => (zoom = 1)}
  >
    <Icon name="fit-width" size={13} />
  </button>
</div>

<style>
  .zoom-bar {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 0 6px;
    flex: none;
    font-size: 11px;
    color: var(--text-faint);
  }

  .zoom-info {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .zoom-value {
    min-width: 46px;
    padding: 2px 4px;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
  }

  .zoom-value:hover {
    border-color: var(--border);
  }
</style>
