<script lang="ts">
  let {
    name,
    size = 16,
    class: className = "",
  }: { name: string; size?: number; class?: string } = $props();

  type IconDef = {
    paths?: string[];
    circles?: [number, number, number][];
    rects?: [number, number, number, number, number][];
  };

  const icons: Record<string, IconDef> = {
    home: { paths: ["M3 10.5 12 3l9 7.5V21a1 1 0 0 1-1 1h-5v-7H9v7H4a1 1 0 0 1-1-1z"] },
    "arrow-left": { paths: ["M19 12H5", "M12 19l-7-7 7-7"] },
    "arrow-right": { paths: ["M5 12h14", "M12 5l7 7-7 7"] },
    "arrow-up": { paths: ["M12 19V5", "M5 12l7-7 7 7"] },
    "arrow-down": { paths: ["M12 5v14", "M19 12l-7 7-7-7"] },
    sort: { paths: ["M8 4v16", "M4 8l4-4 4 4", "M16 20V4", "M12 16l4 4 4-4"] },
    refresh: { paths: ["M21 12a9 9 0 1 1-2.64-6.36", "M21 3v6h-6"] },
    plus: { paths: ["M12 5v14", "M5 12h14"] },
    minus: { paths: ["M5 12h14"] },
    "zoom-in": { paths: ["M21 21l-4.35-4.35", "M11 8v6", "M8 11h6"], circles: [[11, 11, 8]] },
    "zoom-out": { paths: ["M21 21l-4.35-4.35", "M8 11h6"], circles: [[11, 11, 8]] },
    "fit-width": { paths: ["M3 12h18", "M7 8l-4 4 4 4", "M17 8l4 4-4 4"] },
    x: { paths: ["M18 6 6 18", "M6 6l12 12"] },
    "chevron-left": { paths: ["M15 18l-6-6 6-6"] },
    "chevron-right": { paths: ["M9 18l6-6-6-6"] },
    "chevron-down": { paths: ["M6 9l6 6 6-6"] },
    folder: {
      paths: [
        "M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
      ],
    },
    "folder-open": {
      paths: [
        "M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v1H3z",
        "M3 10h18l-2 9H5z",
      ],
    },
    "folder-plus": {
      paths: [
        "M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
        "M12 11v6",
        "M9 14h6",
      ],
    },
    file: { paths: ["M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z", "M14 2v6h6"] },
    "file-plus": {
      paths: ["M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z", "M14 2v6h6", "M12 18v-6", "M9 15h6"],
    },
    code: { paths: ["M16 18l6-6-6-6", "M8 6l-6 6 6 6"] },
    terminal: { paths: ["M4 17l6-6-6-6", "M12 19h8"] },
    shield: {
      paths: [
        "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z",
      ],
    },
    external: {
      paths: [
        "M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6",
        "M15 3h6v6",
        "M10 14 21 3",
      ],
    },
    eye: {
      paths: ["M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"],
      circles: [[12, 12, 3]],
    },
    copy: {
      paths: ["M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"],
      rects: [[9, 9, 13, 13, 2]],
    },
    cut: {
      paths: [
        "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
        "M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
        "M20 4 8.12 15.88",
        "M14.47 14.48 20 20",
        "M8.12 8.12 12 12",
      ],
    },
    clipboard: {
      paths: ["M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"],
      rects: [[8, 2, 8, 4, 1]],
    },
    edit: {
      paths: [
        "M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7",
        "M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4z",
      ],
    },
    trash: {
      paths: [
        "M3 6h18",
        "M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6",
        "M10 11v6",
        "M14 11v6",
        "M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2",
      ],
    },
    info: { paths: ["M12 16v-4", "M12 8h.01"], circles: [[12, 12, 10]] },
    lock: {
      paths: ["M7 11V7a5 5 0 0 1 10 0v4"],
      rects: [[4, 11, 16, 10, 2]],
    },
    unlock: {
      paths: ["M7 11V7a5 5 0 0 1 9.9-1"],
      rects: [[3, 11, 18, 11, 2]],
    },
    activity: { paths: ["M22 12h-4l-3 9L9 3l-3 9H2"] },
    settings: {
      paths: ["M4 21v-7", "M4 10V3", "M12 21v-9", "M12 8V3", "M20 21v-5", "M20 12V3", "M1 14h6", "M9 8h6", "M17 16h6"],
    },
    network: {
      paths: ["M5 12.55a11 11 0 0 1 14.08 0", "M1.42 9a16 16 0 0 1 21.16 0", "M8.53 16.11a6 6 0 0 1 6.95 0", "M12 20h.01"],
    },
    globe: {
      paths: ["M2 12h20", "M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"],
      circles: [[12, 12, 10]],
    },
    drive: {
      paths: ["M22 12H2", "M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z", "M6 16h.01", "M10 16h.01"],
    },
    desktop: { paths: ["M8 21h8", "M12 17v4"], rects: [[2, 3, 20, 14, 2]] },
    computer: {
      paths: ["M7 21h10", "M12 14v7", "M4 17h16"],
      rects: [[2, 3, 20, 12, 2]],
    },
    documents: {
      paths: ["M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z", "M14 2v6h6", "M16 13H8", "M16 17H8", "M10 9H8"],
    },
    downloads: {
      paths: ["M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4", "M7 10l5 5 5-5", "M12 15V3"],
    },
    pictures: {
      paths: ["M21 15l-5-5L5 21"],
      circles: [[8.5, 8.5, 1.5]],
      rects: [[3, 3, 18, 18, 2]],
    },
    music: {
      paths: ["M9 18V5l12-2v13"],
      circles: [[6, 18, 3], [18, 16, 3]],
    },
    videos: { paths: ["M23 7l-7 5 7 5V7z"], rects: [[1, 5, 15, 14, 2]] },
    sidebar: { paths: ["M9 3v18"], rects: [[3, 3, 18, 18, 2]] },
    keyboard: {
      paths: ["M6 9h.01", "M10 9h.01", "M14 9h.01", "M18 9h.01", "M8 13h.01", "M12 13h.01", "M16 13h.01"],
      rects: [[2, 5, 20, 14, 2]],
    },
    search: { paths: ["M21 21l-4.35-4.35"], circles: [[11, 11, 8]] },
    stop: { rects: [[6, 6, 12, 12, 2]] },
    link: {
      paths: [
        "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71",
        "M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71",
      ],
    },
    check: { paths: ["M20 6 9 17l-5-5"] },
    alert: { paths: ["M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z", "M12 9v4", "M12 17h.01"] },
    rocket: {
      paths: [
        "M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z",
        "M12 15l-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z",
        "M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0",
        "M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5",
      ],
    },
    plug: { paths: ["M12 22v-5", "M9 8V2", "M15 8V2", "M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8z"] },
    unplug: { paths: ["M2 2l20 20", "M12 22v-5", "M9 8V2", "M15 8V2", "M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8z"] },
    "check-square": { paths: ["M9 11l3 3L22 4", "M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"] },
    user: { paths: ["M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2"], circles: [[12, 7, 4]] },
    "hard-drive": { paths: ["M22 12H2", "M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"] },
    star: { paths: ["M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01z"] },
    moon: { paths: ["M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"] },
    printer: {
      paths: [
        "M6 9V2h12v7",
        "M6 18H4a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2",
      ],
      rects: [[6, 14, 12, 8, 1]],
    },
    "rotate-cw": { paths: ["M21 12a9 9 0 1 1-2.64-6.36", "M21 3v6h-6"] },
    "rotate-ccw": { paths: ["M3 12a9 9 0 1 0 2.64-6.36", "M3 3v6h6"] },
    "fit-page": {
      paths: [
        "M4 9V5a1 1 0 0 1 1-1h4",
        "M20 9V5a1 1 0 0 0-1-1h-4",
        "M4 15v4a1 1 0 0 0 1 1h4",
        "M20 15v4a1 1 0 0 1-1 1h-4",
      ],
    },
    more: { paths: ["M5 12h.01", "M12 12h.01", "M19 12h.01"] },
    "loader": { paths: ["M21 12a9 9 0 1 1-6.219-8.56"] },
    smartphone: {
      paths: ["M12 18h.01"],
      rects: [[7, 2, 10, 20, 2]],
    },
    upload: {
      paths: ["M12 16V4", "M6 10l6-6 6 6", "M4 20h16"],
    },
    list: { paths: ["M8 6h13", "M8 12h13", "M8 18h13", "M3 6h.01", "M3 12h.01", "M3 18h.01"] },
    grid: {
      rects: [
        [3, 3, 7, 7, 1.5],
        [14, 3, 7, 7, 1.5],
        [3, 14, 7, 7, 1.5],
        [14, 14, 7, 7, 1.5],
      ],
    },
    undo: { paths: ["M9 14 4 9l5-5", "M4 9h10a6 6 0 0 1 0 12h-3"] },
    columns: {
      paths: ["M9 4v16", "M15 4v16"],
      rects: [[3, 4, 18, 16, 2]],
    },
    compare: {
      rects: [
        [3, 4, 7, 16, 1.5],
        [14, 4, 7, 16, 1.5],
      ],
    },
    camera: {
      paths: [
        "M23 19a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4l2-3h6l2 3h4a2 2 0 0 1 2 2z",
      ],
      circles: [[12, 13, 4]],
    },
  };
</script>

<svg
  class="icon {className}"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#each icons[name]?.paths ?? [] as d}
    <path {d} />
  {/each}
  {#each icons[name]?.rects ?? [] as rect}
    <rect x={rect[0]} y={rect[1]} width={rect[2]} height={rect[3]} rx={rect[4]} />
  {/each}
  {#each icons[name]?.circles ?? [] as circle}
    <circle cx={circle[0]} cy={circle[1]} r={circle[2]} />
  {/each}
</svg>

<style>
  .icon {
    flex: none;
    display: block;
    /* 圖示風格隨主題 CSS 變數變（線寬／線帽／雙色填色／光暈），只改呈現 */
    stroke-width: var(--icon-stroke-width, 1.8);
    stroke-linecap: var(--icon-linecap, round);
    stroke-linejoin: var(--icon-linejoin, round);
    fill: var(--icon-fill, none);
    filter: var(--icon-filter, none);
  }
</style>
