<script lang="ts">
  import { FILE_ICON_DEFS, resolveFileIcon } from "$lib/fileIcons";

  let {
    name,
    extension = null,
    size = 16,
    class: className = "",
  }: {
    name: string;
    extension?: string | null;
    size?: number;
    class?: string;
  } = $props();

  const spec = $derived(resolveFileIcon(name, extension));
  const def = $derived(FILE_ICON_DEFS[spec.icon] ?? FILE_ICON_DEFS.file);
  const strokeWidth = $derived(size >= 28 ? 1.6 : 1.8);
</script>

<svg
  class="type-icon {className}"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={strokeWidth}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  style:color={spec.color ?? undefined}
>
  {#each def.paths ?? [] as d}
    <path {d} />
  {/each}
  {#each def.rects ?? [] as rect}
    <rect x={rect[0]} y={rect[1]} width={rect[2]} height={rect[3]} rx={rect[4]} />
  {/each}
  {#each def.circles ?? [] as circle}
    <circle cx={circle[0]} cy={circle[1]} r={circle[2]} />
  {/each}
</svg>

<style>
  .type-icon {
    flex: none;
    display: block;
    /* 跟隨主題圖示風格；類型辨識色（style:color）不變 */
    stroke-width: var(--icon-stroke-width, 1.8);
    stroke-linecap: var(--icon-linecap, round);
    stroke-linejoin: var(--icon-linejoin, round);
    fill: var(--icon-fill, none);
    filter: var(--icon-filter, none);
  }
</style>
