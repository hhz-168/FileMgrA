<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "svelte-i18n";
  import type { PDFDocumentLoadingTask, PDFDocumentProxy, RenderTask, TextLayer } from "pdfjs-dist";
  import { chunkSizeFor, readRange } from "$lib/preview/fileBytes";
  import { handleZoomWheel } from "$lib/preview/zoom";
  import ZoomBar from "./ZoomBar.svelte";

  let {
    path,
    size,
    onError,
  }: { path: string; size: number; onError: (err: unknown) => void } = $props();

  const MAX_CANVAS_PIXELS = 16_000_000;

  let scroller = $state<HTMLDivElement | null>(null);
  let pagesHost = $state<HTMLDivElement | null>(null);
  let loading = $state(true);
  let spinnerVisible = $state(false);
  let totalPages = $state(0);
  let zoom = $state(1);
  let relayout: (() => void) | null = null;

  $effect(() => {
    void zoom;
    relayout?.();
  });

  onMount(() => {
    if (!scroller || !pagesHost) return;
    const scrollEl: HTMLDivElement = scroller;
    const host: HTMLDivElement = pagesHost;

    let disposed = false;
    let pdfjsMod: typeof import("pdfjs-dist") | null = null;
    let loadingTask: PDFDocumentLoadingTask | null = null;
    let doc: PDFDocumentProxy | null = null;
    let observer: IntersectionObserver | null = null;
    let resizeObserver: ResizeObserver | null = null;
    let resizeTimer: ReturnType<typeof setTimeout> | null = null;
    let aspect = 1.414;
    let pageWidth = 0;
    const pending = new Set<number>();
    const tasks = new Map<number, RenderTask>();
    const textLayers = new Map<number, TextLayer>();
    const tokens = new Map<number, number>();
    let tokenSeq = 0;
    const rendered = new Set<number>();
    const slots: HTMLDivElement[] = [];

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
        const base = page.getViewport({ scale: 1 });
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
        const viewport = page.getViewport({ scale: cssScale * outputScale });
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
            const textViewport = page.getViewport({ scale: cssScale });
            const textLayer = new pdfjsMod.TextLayer({
              textContentSource: page.streamTextContent(),
              container: textDiv,
              viewport: textViewport,
            });
            textLayers.set(pageNum, textLayer);
            // 文字層不阻塞畫布顯示；失敗或取消都不影響已繪製的頁面
            void textLayer
              .render()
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
      const height = `${Math.floor(pageWidth * aspect)}px`;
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
    }

    const onWheel = (event: WheelEvent) => {
      handleZoomWheel(event, zoom, (value) => (zoom = value));
    };
    scrollEl.addEventListener("wheel", onWheel, { passive: false });
    // 載入很快時不顯示 spinner，避免切換檔案時閃一下
    const spinnerTimer = setTimeout(() => {
      if (!disposed) spinnerVisible = true;
    }, 250);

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
        aspect = base.height / base.width;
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
        relayout = () => applyWidth();
        // 先畫好第一頁再結束載入狀態，避免出現「spinner → 空白頁 → 內容」的多段閃爍
        await renderPage(1);
        if (disposed) return;
        clearTimeout(spinnerTimer);
        spinnerVisible = false;
        loading = false;
        observeSlots();

        resizeObserver = new ResizeObserver(() => {
          if (resizeTimer) clearTimeout(resizeTimer);
          resizeTimer = setTimeout(() => applyWidth(), 150);
        });
        resizeObserver.observe(scrollEl);
      } catch (err) {
        fail(err);
      }
    })();

    return () => {
      disposed = true;
      relayout = null;
      clearTimeout(spinnerTimer);
      scrollEl.removeEventListener("wheel", onWheel);
      if (resizeTimer) clearTimeout(resizeTimer);
      observer?.disconnect();
      resizeObserver?.disconnect();
      for (const task of tasks.values()) task.cancel();
      tasks.clear();
      for (const layer of textLayers.values()) layer.cancel();
      textLayers.clear();
      void loadingTask?.destroy();
    };
  });
</script>

<ZoomBar bind:zoom fitMode>
  {#snippet info()}
    {#if totalPages > 0}{$t("dialog.previewPages", { values: { count: totalPages } })}{/if}
  {/snippet}
</ZoomBar>
<div class="pdf-scroll" bind:this={scroller}>
  {#if loading && spinnerVisible}
    <div class="pdf-state">
      <span class="spinner"></span>
      <span>{$t("dialog.previewLoading")}</span>
    </div>
  {/if}
  <div class="pdf-pages" bind:this={pagesHost}></div>
</div>

<style>
  .pdf-scroll {
    flex: 1;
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
</style>
