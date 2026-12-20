<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import type { PDFDocumentLoadingTask, PDFDocumentProxy, RenderTask, TextLayer } from "pdfjs-dist";
  import { api } from "$lib/api";
  import { app } from "$lib/state/app.svelte";
  import { chunkSizeFor, readRange } from "$lib/preview/fileBytes";
  import { handleZoomWheel, stepZoom, ZOOM_MAX, ZOOM_MIN } from "$lib/preview/zoom";
  import Icon from "../Icon.svelte";

  let {
    path,
    size,
    onError,
  }: { path: string; size: number; onError: (err: unknown) => void } = $props();

  type PdfEngine = {
    scrollToPage(page: number): void;
    search(query: string): void;
  };

  const MAX_CANVAS_PIXELS = 16_000_000;
  const modKey = /mac/i.test(navigator.platform) ? "⌘" : "Ctrl";

  let scroller = $state<HTMLDivElement | null>(null);
  let pagesHost = $state<HTMLDivElement | null>(null);
  let thumbHost = $state<HTMLElement | null>(null);
  let pageInputEl = $state<HTMLInputElement | null>(null);
  let searchInputEl = $state<HTMLInputElement | null>(null);
  let moreWrapEl = $state<HTMLDivElement | null>(null);

  let loading = $state(true);
  let spinnerVisible = $state(false);
  let totalPages = $state(0);
  let currentPage = $state(1);
  let pageField = $state("1");
  let zoom = $state(1);
  let rotation = $state(0);
  let sidebarOpen = $state(false);
  let menuOpen = $state(false);
  let searchOpen = $state(false);
  let searchQuery = $state("");
  let searchMatches = $state<number[]>([]);
  let searchIndex = $state(0);
  let searchBusy = $state(false);

  let relayout: (() => void) | null = null;
  let engine: PdfEngine | null = null;
  let thumbApi: { refresh: (force: boolean) => void } | null = null;
  let activeSearchQuery = "";
  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  const pageNumbers = $derived(Array.from({ length: totalPages }, (_, index) => index + 1));
  const zoomOutLabel = $derived($t("dialog.previewZoomOut", { values: { mod: modKey } }));
  const zoomInLabel = $derived($t("dialog.previewZoomIn", { values: { mod: modKey } }));
  const searchCountLabel = $derived.by(() => {
    if (!searchQuery.trim()) return "";
    if (searchBusy) return "…";
    if (searchMatches.length === 0) return $t("dialog.previewSearchNoResults");
    return $t("dialog.previewPageOf", {
      values: { current: searchIndex + 1, total: searchMatches.length },
    });
  });

  $effect(() => {
    void zoom;
    void rotation;
    void sidebarOpen;
    untrack(() => relayout?.());
  });

  $effect(() => {
    const open = sidebarOpen;
    const total = totalPages;
    void rotation;
    if (!open || total === 0) return;
    untrack(() => {
      requestAnimationFrame(() => {
        if (sidebarOpen) thumbApi?.refresh(true);
      });
    });
  });

  function selectPageInput() {
    requestAnimationFrame(() => pageInputEl?.select());
  }

  function commitPageField() {
    if (totalPages <= 0) return;
    const parsed = Number.parseInt(pageField, 10);
    if (!Number.isFinite(parsed)) {
      pageField = String(currentPage);
      return;
    }
    const target = Math.min(totalPages, Math.max(1, parsed));
    pageField = String(target);
    engine?.scrollToPage(target);
  }

  function handlePageKeydown(event: KeyboardEvent) {
    if (event.key === "Enter") {
      event.preventDefault();
      commitPageField();
      pageInputEl?.blur();
    } else if (event.key === "Escape") {
      event.preventDefault();
      pageField = String(currentPage);
      pageInputEl?.blur();
    }
  }

  function rotateRight() {
    menuOpen = false;
    rotation = (rotation + 90) % 360;
  }

  function rotateLeft() {
    menuOpen = false;
    rotation = (rotation + 270) % 360;
  }

  function openSearch() {
    menuOpen = false;
    searchOpen = true;
    requestAnimationFrame(() => {
      searchInputEl?.focus();
      searchInputEl?.select();
    });
  }

  function closeSearch() {
    searchOpen = false;
    searchQuery = "";
    searchMatches = [];
    searchIndex = 0;
    searchBusy = false;
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
    engine?.search("");
  }

  function toggleSearch() {
    if (searchOpen) closeSearch();
    else openSearch();
  }

  function handleSearchInput(event: Event) {
    searchQuery = (event.currentTarget as HTMLInputElement).value;
    searchMatches = [];
    searchIndex = 0;
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
    if (!searchQuery.trim()) {
      searchBusy = false;
      engine?.search("");
      return;
    }
    searchBusy = true;
    const query = searchQuery;
    searchTimer = setTimeout(() => {
      searchTimer = null;
      engine?.search(query);
    }, 180);
  }

  function nextMatch() {
    if (searchMatches.length === 0) return;
    searchIndex = (searchIndex + 1) % searchMatches.length;
    engine?.scrollToPage(searchMatches[searchIndex]);
  }

  function prevMatch() {
    if (searchMatches.length === 0) return;
    searchIndex = (searchIndex - 1 + searchMatches.length) % searchMatches.length;
    engine?.scrollToPage(searchMatches[searchIndex]);
  }

  function handleSearchKeydown(event: KeyboardEvent) {
    if (event.key === "Enter") {
      event.preventDefault();
      const query = searchQuery.trim();
      if (!query) return;
      if (searchTimer) {
        clearTimeout(searchTimer);
        searchTimer = null;
      }
      if (searchMatches.length === 0 || searchBusy) {
        engine?.search(query);
      } else if (event.shiftKey) {
        prevMatch();
      } else {
        nextMatch();
      }
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeSearch();
    }
  }

  async function copySelection() {
    const text = window.getSelection()?.toString() ?? "";
    if (!text) return;
    try {
      await writeText(text);
      app.toast("success", $t("toast.copiedText"));
    } catch (err) {
      app.errorToast(err);
    }
  }

  async function printPdf() {
    menuOpen = false;
    try {
      await api.printFile(path);
    } catch (err) {
      app.errorToast(err);
    }
  }

  function openExternal() {
    menuOpen = false;
    void app.openDefault(path);
  }

  onMount(() => {
    if (!scroller || !pagesHost) return;
    const scrollEl: HTMLDivElement = scroller;
    const host: HTMLDivElement = pagesHost;

    let disposed = false;
    let pdfjsMod: typeof import("pdfjs-dist") | null = null;
    let loadingTask: PDFDocumentLoadingTask | null = null;
    let doc: PDFDocumentProxy | null = null;
    let observer: IntersectionObserver | null = null;
    let thumbObserver: IntersectionObserver | null = null;
    let resizeObserver: ResizeObserver | null = null;
    let resizeTimer: ReturnType<typeof setTimeout> | null = null;
    let scrollRaf = 0;
    let baseAspect = 1.414;
    let pageWidth = 0;
    let searchRun = 0;
    const pending = new Set<number>();
    const tasks = new Map<number, RenderTask>();
    const textLayers = new Map<number, TextLayer>();
    const tokens = new Map<number, number>();
    let tokenSeq = 0;
    const rendered = new Set<number>();
    const slots: HTMLDivElement[] = [];
    let thumbTokenSeq = 0;
    const thumbPending = new Map<number, number>();
    const thumbTasks = new Set<RenderTask>();

    const targetWidth = () => Math.max(120, Math.floor((scrollEl.clientWidth - 20) * zoom));

    function fail(err: unknown) {
      if (disposed) return;
      disposed = true;
      onError(err);
    }

    function releasePage(pageNum: number) {
      tokens.delete(pageNum);
      tasks.get(pageNum)?.cancel();
      tasks.delete(pageNum);
      textLayers.get(pageNum)?.cancel();
      textLayers.delete(pageNum);
      pending.delete(pageNum);
      rendered.delete(pageNum);
    }

    function clearPage(pageNum: number) {
      releasePage(pageNum);
      const slot = slots[pageNum - 1];
      slot?.replaceChildren();
      slot?.classList.remove("rendered");
    }

    // 寬度改變時先保留舊畫布，等新畫布完成再整頁替換，避免先清空造成白畫面閃爍
    function invalidatePage(pageNum: number) {
      releasePage(pageNum);
    }

    function rotatedAspect() {
      return rotation % 180 === 0 ? baseAspect : 1 / baseAspect;
    }

    function applyHighlightToSlot(pageNum: number) {
      const slot = slots[pageNum - 1];
      if (!slot) return;
      const needle = activeSearchQuery.trim().toLowerCase();
      const textDiv = slot.querySelector(".textLayer");
      if (!textDiv) return;
      for (const span of textDiv.querySelectorAll("span")) {
        const hit =
          needle.length > 0 && (span.textContent ?? "").toLowerCase().includes(needle);
        span.classList.toggle("pdf-search-hit", hit);
      }
    }

    function applyHighlightAll() {
      for (const pageNum of rendered) applyHighlightToSlot(pageNum);
    }

    function updateCurrentPage() {
      if (slots.length === 0) return;
      const probe = scrollEl.scrollTop + scrollEl.clientHeight * 0.35;
      let page = 1;
      for (let i = 0; i < slots.length; i++) {
        if (slots[i].offsetTop <= probe) page = i + 1;
        else break;
      }
      if (page !== currentPage) currentPage = page;
      if (document.activeElement !== pageInputEl) pageField = String(currentPage);
    }

    function scrollToPage(page: number) {
      if (slots.length === 0) return;
      const clamped = Math.max(1, Math.min(slots.length, Math.round(page)));
      const slot = slots[clamped - 1];
      if (!slot) return;
      scrollEl.scrollTop = slot.offsetTop;
      currentPage = clamped;
      if (document.activeElement !== pageInputEl) pageField = String(clamped);
    }

    async function renderPage(pageNum: number) {
      if (!doc || pending.has(pageNum) || rendered.has(pageNum)) return;
      const slot = slots[pageNum - 1];
      if (!slot) return;
      const token = ++tokenSeq;
      tokens.set(pageNum, token);
      pending.add(pageNum);
      const width = pageWidth;
      try {
        const page = await doc.getPage(pageNum);
        if (disposed || tokens.get(pageNum) !== token || width !== pageWidth) return;
        const viewRotation = (page.rotate + rotation) % 360;
        const base = page.getViewport({ scale: 1, rotation: viewRotation });
        const cssScale = width / base.width;
        const cssWidth = Math.floor(base.width * cssScale);
        const cssHeight = Math.floor(base.height * cssScale);
        // 混合頁面尺寸時，先依實際頁面比例調整佔位高度，避免渲染後版面跳動
        slot.style.height = `${cssHeight}px`;
        // 放大時限制單頁畫布像素，超過就降低實際解析度、以 CSS 拉伸顯示
        let outputScale = Math.min(window.devicePixelRatio || 1, 2);
        const cssArea = Math.max(1, cssWidth * cssHeight);
        if (cssArea * outputScale * outputScale > MAX_CANVAS_PIXELS) {
          outputScale = Math.sqrt(MAX_CANVAS_PIXELS / cssArea);
        }
        const viewport = page.getViewport({
          scale: cssScale * outputScale,
          rotation: viewRotation,
        });
        const canvas = document.createElement("canvas");
        canvas.width = Math.floor(viewport.width);
        canvas.height = Math.floor(viewport.height);
        canvas.style.width = `${cssWidth}px`;
        canvas.style.height = `${cssHeight}px`;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        const task = page.render({ canvasContext: ctx, viewport, canvas });
        tasks.set(pageNum, task);
        await task.promise;
        if (disposed || tokens.get(pageNum) !== token || width !== pageWidth) return;
        slot.style.height = canvas.style.height;
        slot.style.setProperty("--total-scale-factor", String(cssScale));

        const textDiv = document.createElement("div");
        textDiv.className = "textLayer";
        slot.style.width = `${cssWidth}px`;
        slot.replaceChildren(canvas, textDiv);
        slot.classList.add("rendered");
        rendered.add(pageNum);

        if (pdfjsMod) {
          try {
            const textViewport = page.getViewport({ scale: cssScale, rotation: viewRotation });
            const textLayer = new pdfjsMod.TextLayer({
              textContentSource: page.streamTextContent(),
              container: textDiv,
              viewport: textViewport,
            });
            textLayers.set(pageNum, textLayer);
            // 文字層不阻塞畫布顯示；失敗或取消都不影響已繪製的頁面
            void textLayer
              .render()
              .then(() => {
                if (disposed || tokens.get(pageNum) !== token) return;
                applyHighlightToSlot(pageNum);
              })
              .catch((err) => {
                if ((err as { name?: string })?.name !== "AbortException") {
                  console.warn("pdf text layer failed", pageNum, err);
                }
              })
              .finally(() => {
                if (textLayers.get(pageNum) === textLayer) textLayers.delete(pageNum);
              });
          } catch (err) {
            // 文字層建構失敗不能讓已畫好的畫布一起被打成錯誤
            console.warn("pdf text layer init failed", pageNum, err);
          }
        }
      } catch (err) {
        if ((err as { name?: string })?.name !== "RenderingCancelledException") fail(err);
      } finally {
        if (tokens.get(pageNum) === token) {
          tasks.delete(pageNum);
          pending.delete(pageNum);
        }
      }
    }

    async function renderThumb(pageNum: number, canvas: HTMLCanvasElement) {
      if (disposed || !doc || canvas.dataset.thumbDone === "1") return;
      if (thumbPending.has(pageNum)) return;
      const token = ++thumbTokenSeq;
      thumbPending.set(pageNum, token);
      try {
        const page = await doc.getPage(pageNum);
        if (disposed || thumbPending.get(pageNum) !== token) return;
        const rot = (page.rotate + rotation) % 360;
        const base = page.getViewport({ scale: 1, rotation: rot });
        const cssWidth = 112;
        const cssHeight = Math.max(1, Math.round((base.height / base.width) * cssWidth));
        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        const viewport = page.getViewport({
          scale: (cssWidth / base.width) * dpr,
          rotation: rot,
        });
        canvas.width = Math.max(1, Math.floor(viewport.width));
        canvas.height = Math.max(1, Math.floor(viewport.height));
        canvas.style.width = `${cssWidth}px`;
        canvas.style.height = `${cssHeight}px`;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        const task = page.render({ canvasContext: ctx, viewport, canvas });
        thumbTasks.add(task);
        try {
          await task.promise;
        } finally {
          thumbTasks.delete(task);
        }
        if (disposed || thumbPending.get(pageNum) !== token) return;
        canvas.dataset.thumbDone = "1";
      } catch (err) {
        if ((err as { name?: string })?.name !== "RenderingCancelledException") {
          console.warn("pdf thumbnail failed", pageNum, err);
        }
      } finally {
        if (thumbPending.get(pageNum) === token) thumbPending.delete(pageNum);
      }
    }

    function refreshThumbs(force = false) {
      const host = thumbHost;
      if (disposed || !host || !doc) return;
      thumbObserver?.disconnect();
      if (force) {
        thumbTokenSeq++;
        thumbPending.clear();
        for (const task of thumbTasks) task.cancel();
        thumbTasks.clear();
        for (const canvas of host.querySelectorAll<HTMLCanvasElement>("canvas[data-thumb-page]")) {
          delete canvas.dataset.thumbDone;
          const ctx = canvas.getContext("2d");
          if (ctx) ctx.clearRect(0, 0, canvas.width, canvas.height);
        }
      }
      thumbObserver = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (!entry.isIntersecting) continue;
            const canvas = entry.target as HTMLCanvasElement;
            const pageNum = Number(canvas.dataset.thumbPage);
            if (pageNum) void renderThumb(pageNum, canvas);
          }
        },
        { root: host, rootMargin: "300px 0px" }
      );
      for (const canvas of host.querySelectorAll<HTMLCanvasElement>("canvas[data-thumb-page]")) {
        if (canvas.dataset.thumbDone !== "1") thumbObserver.observe(canvas);
      }
    }

    function observeSlots() {
      observer?.disconnect();
      observer = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            const pageNum = Number((entry.target as HTMLElement).dataset.page);
            if (entry.isIntersecting) void renderPage(pageNum);
            else clearPage(pageNum);
          }
        },
        { root: scrollEl, rootMargin: "600px 0px" }
      );
      for (const slot of slots) observer.observe(slot);
    }

    function layoutSlots() {
      const height = `${Math.floor(pageWidth * rotatedAspect())}px`;
      for (const slot of slots) {
        // 已繪製但被 invalidate 的舊畫布仍保留原尺寸，等新畫布完成再一起替換，避免被裁切閃一下
        if (slot.classList.contains("rendered")) continue;
        slot.style.width = `${pageWidth}px`;
        slot.style.height = height;
      }
    }

    function applyWidth(force = false) {
      if (disposed || slots.length === 0) return;
      const next = targetWidth();
      if (!force && Math.abs(next - pageWidth) < 4) return;
      const ratioY = scrollEl.scrollHeight > 0 ? scrollEl.scrollTop / scrollEl.scrollHeight : 0;
      const ratioX = scrollEl.scrollWidth > 0 ? scrollEl.scrollLeft / scrollEl.scrollWidth : 0;
      pageWidth = next;
      for (let i = 1; i <= slots.length; i++) invalidatePage(i);
      layoutSlots();
      scrollEl.scrollTop = ratioY * scrollEl.scrollHeight;
      scrollEl.scrollLeft = ratioX * scrollEl.scrollWidth;
      observeSlots();
      updateCurrentPage();
    }

    function performSearch(query: string) {
      const run = ++searchRun;
      const needle = query.trim().toLowerCase();
      activeSearchQuery = query.trim();
      applyHighlightAll();
      if (!doc || !needle) {
        searchBusy = false;
        searchMatches = [];
        searchIndex = 0;
        return;
      }
      searchBusy = true;
      const docRef = doc;
      void (async () => {
        const found: number[] = [];
        const MAX_HITS = 1000;
        for (let i = 1; i <= docRef.numPages; i++) {
          if (disposed || run !== searchRun) return;
          try {
            const page = await docRef.getPage(i);
            if (disposed || run !== searchRun) return;
            const content = await page.getTextContent();
            if (disposed || run !== searchRun) return;
            let pageHits = 0;
            for (const item of content.items) {
              if (!("str" in item)) continue;
              const text = (item.str ?? "").toLowerCase();
              if (!text) continue;
              let from = 0;
              while (true) {
                const at = text.indexOf(needle, from);
                if (at === -1) break;
                pageHits++;
                from = at + needle.length;
                if (found.length + pageHits >= MAX_HITS) break;
              }
              if (found.length + pageHits >= MAX_HITS) break;
            }
            for (let k = 0; k < pageHits && found.length < MAX_HITS; k++) found.push(i);
            if (found.length >= MAX_HITS) break;
          } catch (err) {
            if ((err as { name?: string })?.name !== "AbortException") {
              console.warn("pdf search failed on page", i, err);
            }
          }
        }
        if (disposed || run !== searchRun) return;
        searchBusy = false;
        searchMatches = found;
        searchIndex = 0;
        if (found.length > 0) {
          scrollToPage(found[0]);
          applyHighlightAll();
        }
      })();
    }

    const onWheel = (event: WheelEvent) => {
      handleZoomWheel(event, zoom, (value) => (zoom = value));
    };
    scrollEl.addEventListener("wheel", onWheel, { passive: false });

    const onScroll = () => {
      if (scrollRaf) return;
      scrollRaf = requestAnimationFrame(() => {
        scrollRaf = 0;
        if (!disposed) updateCurrentPage();
      });
    };
    scrollEl.addEventListener("scroll", onScroll, { passive: true });

    // 載入很快時不顯示 spinner，避免切換檔案時閃一下
    const spinnerTimer = setTimeout(() => {
      if (!disposed) spinnerVisible = true;
    }, 250);

    relayout = () => applyWidth(true);
    engine = { scrollToPage, search: performSearch };
    thumbApi = { refresh: refreshThumbs };

    (async () => {
      try {
        const [pdfjs, worker] = await Promise.all([
          import("pdfjs-dist"),
          import("pdfjs-dist/build/pdf.worker.min.mjs?url"),
        ]);
        if (disposed) return;
        pdfjsMod = pdfjs;
        pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
        const chunkSize = chunkSizeFor(path);

        // pdf.js 只會向這裡要它需要的位元組區段，大檔也不會整份讀進來
        const transport = new pdfjs.PDFDataRangeTransport(size, null);
        transport.requestDataRange = (begin: number, end: number) => {
          void (async () => {
            try {
              const total = Math.max(0, end - begin);
              const combined = new Uint8Array(new ArrayBuffer(total));
              let written = 0;
              for (
                let offset = begin;
                offset < end && written < total && !disposed;
                offset += chunkSize
              ) {
                const chunk = await readRange(path, offset, Math.min(chunkSize, end - offset));
                if (disposed) return;
                if (chunk.length === 0) break;
                const take = Math.min(chunk.length, total - written);
                combined.set(chunk.subarray(0, take), written);
                written += take;
              }
              if (disposed) return;
              // pdf.js 對同一個範圍請求只接受一次 onDataRange，必須自行拼成完整區段
              const data = written === total ? combined : combined.slice(0, written);
              transport.onDataRange(begin, data);
            } catch (err) {
              fail(err);
            }
          })();
        };

        loadingTask = pdfjs.getDocument({
          range: transport,
          rangeChunkSize: chunkSize,
          disableAutoFetch: true,
          disableStream: true,
        });
        doc = await loadingTask.promise;
        if (disposed) return;
        const first = await doc.getPage(1);
        if (disposed) return;
        const base = first.getViewport({ scale: 1 });
        baseAspect = base.height / base.width;
        totalPages = doc.numPages;

        for (let i = 1; i <= doc.numPages; i++) {
          const slot = document.createElement("div");
          slot.className = "pdf-page";
          slot.dataset.page = String(i);
          slots.push(slot);
        }
        pageWidth = targetWidth();
        layoutSlots();
        host.replaceChildren(...slots);
        // 先畫好第一頁再結束載入狀態，避免出現「spinner → 空白頁 → 內容」的多段閃爍
        await renderPage(1);
        if (disposed) return;
        clearTimeout(spinnerTimer);
        spinnerVisible = false;
        loading = false;
        currentPage = 1;
        pageField = "1";
        observeSlots();
        updateCurrentPage();

        resizeObserver = new ResizeObserver(() => {
          if (resizeTimer) clearTimeout(resizeTimer);
          resizeTimer = setTimeout(() => applyWidth(), 120);
        });
        resizeObserver.observe(scrollEl);
      } catch (err) {
        fail(err);
      }
    })();

    return () => {
      disposed = true;
      searchRun++;
      relayout = null;
      engine = null;
      thumbApi = null;
      clearTimeout(spinnerTimer);
      if (searchTimer) clearTimeout(searchTimer);
      if (scrollRaf) cancelAnimationFrame(scrollRaf);
      scrollEl.removeEventListener("wheel", onWheel);
      scrollEl.removeEventListener("scroll", onScroll);
      if (resizeTimer) clearTimeout(resizeTimer);
      observer?.disconnect();
      thumbObserver?.disconnect();
      resizeObserver?.disconnect();
      thumbTokenSeq++;
      thumbPending.clear();
      for (const task of thumbTasks) task.cancel();
      thumbTasks.clear();
      for (const task of tasks.values()) task.cancel();
      tasks.clear();
      for (const layer of textLayers.values()) layer.cancel();
      textLayers.clear();
      void loadingTask?.destroy();
    };
  });
</script>

<svelte:window
  onpointerdown={(event) => {
    if (!menuOpen) return;
    if (moreWrapEl && !moreWrapEl.contains(event.target as Node)) menuOpen = false;
  }}
/>

<div class="pdf-root">
  <div class="pdf-toolbar">
    <button
      type="button"
      class="icon-btn tiny"
      class:active={sidebarOpen}
      title={$t("dialog.previewPagesPanel")}
      aria-label={$t("dialog.previewPagesPanel")}
      onclick={() => (sidebarOpen = !sidebarOpen)}
    >
      <Icon name="list" size={15} />
    </button>
    <span class="tb-sep"></span>
    <button
      type="button"
      class="icon-btn tiny"
      title={zoomOutLabel}
      aria-label={zoomOutLabel}
      disabled={zoom <= ZOOM_MIN}
      onclick={() => (zoom = stepZoom(zoom, -1))}
    >
      <Icon name="zoom-out" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={zoomInLabel}
      aria-label={zoomInLabel}
      disabled={zoom >= ZOOM_MAX}
      onclick={() => (zoom = stepZoom(zoom, 1))}
    >
      <Icon name="zoom-in" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewZoomFit")}
      aria-label={$t("dialog.previewZoomFit")}
      disabled={zoom === 1}
      onclick={() => (zoom = 1)}
    >
      <Icon name="fit-width" size={15} />
    </button>
    <span class="tb-sep"></span>
    <div class="page-box">
      <input
        class="page-input"
        type="text"
        inputmode="numeric"
        bind:value={pageField}
        bind:this={pageInputEl}
        disabled={totalPages === 0}
        aria-label={$t("dialog.previewPageOf", {
          values: { current: currentPage, total: totalPages },
        })}
        onfocus={selectPageInput}
        onclick={() => pageInputEl?.select()}
        onkeydown={handlePageKeydown}
        onblur={commitPageField}
      />
      <span class="page-total">
        {$t("dialog.previewPageOfInline", { values: { total: totalPages || "–" } })}
      </span>
    </div>
    <span class="tb-sep"></span>
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewRotateCw")}
      aria-label={$t("dialog.previewRotateCw")}
      onclick={rotateRight}
    >
      <Icon name="rotate-cw" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewCopySelection")}
      aria-label={$t("dialog.previewCopySelection")}
      onmousedown={(event) => event.preventDefault()}
      onclick={copySelection}
    >
      <Icon name="copy" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      class:active={searchOpen}
      title={$t("dialog.previewSearch")}
      aria-label={$t("dialog.previewSearch")}
      onclick={toggleSearch}
    >
      <Icon name="search" size={15} />
    </button>
    <button
      type="button"
      class="icon-btn tiny"
      title={$t("dialog.previewPrint")}
      aria-label={$t("dialog.previewPrint")}
      onclick={printPdf}
    >
      <Icon name="printer" size={15} />
    </button>
    <div class="more-wrap" bind:this={moreWrapEl}>
      <button
        type="button"
        class="icon-btn tiny"
        class:active={menuOpen}
        title={$t("dialog.previewMore")}
        aria-label={$t("dialog.previewMore")}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={(event) => {
          event.stopPropagation();
          menuOpen = !menuOpen;
        }}
      >
        <Icon name="more" size={15} />
      </button>
      {#if menuOpen}
        <div class="more-menu" role="menu">
          <button
            type="button"
            class="menu-item"
            role="menuitem"
            onclick={() => {
              menuOpen = false;
              zoom = 1;
            }}
          >
            <Icon name="fit-width" size={14} />
            <span>{$t("dialog.previewZoomFit")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={rotateLeft}>
            <Icon name="rotate-ccw" size={14} />
            <span>{$t("dialog.previewRotateCcw")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={rotateRight}>
            <Icon name="rotate-cw" size={14} />
            <span>{$t("dialog.previewRotateCw")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={openSearch}>
            <Icon name="search" size={14} />
            <span>{$t("dialog.previewSearch")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={printPdf}>
            <Icon name="printer" size={14} />
            <span>{$t("dialog.previewPrint")}</span>
          </button>
          <button type="button" class="menu-item" role="menuitem" onclick={openExternal}>
            <Icon name="external" size={14} />
            <span>{$t("dialog.previewOpenExternal")}</span>
          </button>
        </div>
      {/if}
    </div>
  </div>

  {#if searchOpen}
    <div class="pdf-search">
      <Icon name="search" size={14} />
      <input
        class="search-input"
        type="text"
        bind:this={searchInputEl}
        value={searchQuery}
        placeholder={$t("dialog.previewSearchPlaceholder")}
        aria-label={$t("dialog.previewSearchPlaceholder")}
        oninput={handleSearchInput}
        onkeydown={handleSearchKeydown}
      />
      <span class="search-count">{searchCountLabel}</span>
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("dialog.previewSearchPrev")}
        aria-label={$t("dialog.previewSearchPrev")}
        disabled={searchMatches.length === 0}
        onclick={prevMatch}
      >
        <Icon name="chevron-left" size={14} />
      </button>
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("dialog.previewSearchNext")}
        aria-label={$t("dialog.previewSearchNext")}
        disabled={searchMatches.length === 0}
        onclick={nextMatch}
      >
        <Icon name="chevron-right" size={14} />
      </button>
      <button
        type="button"
        class="icon-btn tiny"
        title={$t("common.close")}
        aria-label={$t("common.close")}
        onclick={closeSearch}
      >
        <Icon name="x" size={14} />
      </button>
    </div>
  {/if}

  <div class="pdf-body">
    {#if sidebarOpen}
      <aside
        class="pdf-sidebar"
        bind:this={thumbHost}
        aria-label={$t("dialog.previewPagesPanel")}
      >
        {#each pageNumbers as page (page)}
          <button
            type="button"
            class="page-thumb"
            class:active={page === currentPage}
            title={$t("dialog.previewPageLabel", { values: { page } })}
            onclick={() => engine?.scrollToPage(page)}
          >
            <canvas class="page-thumb-canvas" data-thumb-page={page}></canvas>
            <span class="page-thumb-label">
              {$t("dialog.previewPageLabel", { values: { page } })}
            </span>
          </button>
        {/each}
      </aside>
    {/if}
    <div class="pdf-scroll" bind:this={scroller}>
      {#if loading && spinnerVisible}
        <div class="pdf-state">
          <span class="spinner"></span>
          <span>{$t("dialog.previewLoading")}</span>
        </div>
      {/if}
      <div class="pdf-pages" bind:this={pagesHost}></div>
    </div>
  </div>
</div>

<style>
  .pdf-root {
    display: flex;
    flex: 1;
    min-height: 0;
    flex-direction: column;
  }

  .pdf-toolbar {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 1px;
    padding: 3px 4px;
    margin-bottom: 6px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .tb-sep {
    flex: none;
    width: 1px;
    height: 16px;
    margin: 0 3px;
    background: var(--border);
  }

  .page-box {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .page-input {
    width: 34px;
    height: 22px;
    padding: 0 4px;
    text-align: center;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg-panel);
    color: var(--text);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    outline: none;
  }

  .page-input:focus {
    border-color: var(--accent);
  }

  .page-input:disabled {
    opacity: 0.5;
  }

  .page-total {
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .more-wrap {
    position: relative;
    flex: none;
    margin-left: auto;
  }

  .more-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 20;
    display: flex;
    flex-direction: column;
    min-width: 176px;
    padding: 4px;
    background: var(--bg-panel);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: var(--shadow-lg);
  }

  .menu-item {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 8px;
    border-radius: 5px;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    white-space: nowrap;
  }

  .menu-item:hover {
    background: var(--bg-hover);
  }

  .pdf-search {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
    padding: 3px 6px;
    margin-bottom: 6px;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    color: var(--text-muted);
  }

  .search-input {
    flex: 1;
    min-width: 0;
    height: 22px;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    outline: none;
  }

  .search-count {
    flex: none;
    max-width: 110px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .pdf-body {
    display: flex;
    flex: 1;
    min-height: 0;
    gap: 8px;
  }

  .pdf-sidebar {
    display: flex;
    flex: none;
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
    width: 154px;
    padding: 8px;
    overflow-y: auto;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .page-thumb {
    display: flex;
    flex: none;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 6px;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font-size: 11.5px;
    white-space: nowrap;
  }

  .page-thumb:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .page-thumb.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .page-thumb-canvas {
    display: block;
    max-width: 100%;
    background: #ffffff;
    border: 1px solid var(--border);
    border-radius: 2px;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.16);
  }

  .page-thumb.active .page-thumb-canvas {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .page-thumb-label {
    font-size: 11px;
    line-height: 1.2;
    font-variant-numeric: tabular-nums;
  }

  .pdf-scroll {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    /* 先預留捲軸寬度，避免頁面出現時寬度改變而重新排版 */
    scrollbar-gutter: stable;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 10px;
  }

  .pdf-state {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 120px;
    color: var(--text-faint);
    font-size: 12.5px;
  }

  .pdf-pages {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    width: max-content;
    min-width: 100%;
  }

  .pdf-pages :global(.pdf-page) {
    position: relative;
    flex: none;
    background: transparent;
    border-radius: 2px;
    overflow: hidden;
  }

  .pdf-pages :global(.pdf-page.rendered) {
    background: #ffffff;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.18);
  }

  .pdf-pages :global(.pdf-page canvas) {
    display: block;
  }

  .pdf-pages :global(.textLayer) {
    --scale-round-x: 1px;
    --scale-round-y: 1px;
    --min-font-size: 1;
    --text-scale-factor: calc(var(--total-scale-factor) * var(--min-font-size));
    --min-font-size-inv: calc(1 / var(--min-font-size));
    position: absolute;
    inset: 0;
    overflow: hidden;
    opacity: 1;
    line-height: 1;
    letter-spacing: normal;
    word-spacing: normal;
    text-size-adjust: none;
    forced-color-adjust: none;
    transform-origin: 0 0;
    user-select: text;
    -webkit-user-select: text;
  }

  .pdf-pages :global(.textLayer > :not(.markedContent)),
  .pdf-pages :global(.textLayer .markedContent span:not(.markedContent)) {
    z-index: 1;
    --font-height: 0;
    font-size: calc(var(--text-scale-factor) * var(--font-height));
    --scale-x: 1;
    --rotate: 0deg;
    transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--min-font-size-inv));
  }

  .pdf-pages :global(.textLayer .markedContent) {
    display: contents;
  }

  .pdf-pages :global(.textLayer :is(span, br)) {
    color: transparent;
    position: absolute;
    white-space: pre;
    cursor: text;
    transform-origin: 0% 0%;
    -webkit-user-select: text;
    user-select: text;
  }

  .pdf-pages :global(.textLayer ::selection) {
    background: rgba(59, 130, 246, 0.35);
    color: transparent;
  }

  .pdf-pages :global(.textLayer .pdf-search-hit) {
    background: rgba(255, 213, 0, 0.5);
    border-radius: 2px;
  }
</style>
