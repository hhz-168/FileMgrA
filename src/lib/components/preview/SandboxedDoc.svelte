<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "svelte-i18n";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { handleZoomWheel } from "$lib/preview/zoom";
  import ZoomBar from "./ZoomBar.svelte";

  let {
    kind,
    bytes,
    onError,
  }: {
    kind: "docx" | "pptx";
    bytes: Uint8Array<ArrayBuffer>;
    onError: (err: unknown) => void;
  } = $props();

  const SLIDE_WIDTH = 960;
  const SLIDE_GAP = 10;

  // 文件內容來自不受信任的檔案：iframe 不給 allow-scripts，連結裡的 javascript: 不會執行，
  // 也無法存取主視窗的 Tauri IPC。捲動與縮放都由外層處理，iframe 本身不捲動。
  const FRAME_DOC = `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;overflow:hidden;background:#fff;color:#111827;font-family:system-ui,sans-serif}
#content{position:absolute;left:0;top:0;width:max-content;padding:8px;transform-origin:0 0}
.docx-wrapper{background:transparent!important;padding:0!important}
.docx-wrapper>section.docx{margin:0 0 12px!important;box-shadow:0 1px 4px rgba(0,0,0,.15)!important}
.pptx-slide{position:relative;width:${SLIDE_WIDTH}px;margin:0 0 ${SLIDE_GAP}px;background:#fff;overflow:hidden;box-shadow:0 1px 4px rgba(0,0,0,.18)}
.pptx-preview-slide-wrapper{margin:0!important}
</style></head><body data-ready="1"></body></html>`;

  let scroller = $state<HTMLDivElement | null>(null);
  let frame = $state<HTMLIFrameElement | null>(null);
  let rendering = $state(true);
  let spinnerVisible = $state(false);
  let slideCount = $state(0);
  let zoom = $state(1);
  let relayout: (() => void) | null = null;

  $effect(() => {
    void zoom;
    relayout?.();
  });

  function interceptLinks(doc: Document, scrollToAnchor: (target: Element) => void) {
    doc.addEventListener(
      "click",
      (event) => {
        const target = event.target as Element | null;
        const anchor = target?.closest?.("a");
        if (!anchor) return;
        const href = anchor.getAttribute("href") ?? "";
        event.preventDefault();
        if (href.startsWith("#")) {
          const rawId = href.slice(1);
          let id = rawId;
          try {
            id = decodeURIComponent(rawId);
          } catch {
            // 文件內的錨點可能含有不完整的 percent-encoding，保留原始字串
          }
          const dest = id ? (doc.getElementById(id) ?? doc.getElementsByName(id)[0]) : null;
          if (dest) scrollToAnchor(dest);
          return;
        }
        if (/^https?:\/\//i.test(href)) void openUrl(href).catch(() => {});
      },
      true
    );
  }

  function waitForFrame(el: HTMLIFrameElement): Promise<Document> {
    return new Promise((resolve, reject) => {
      let settled = false;
      const finish = (fn: () => void) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        fn();
      };
      const ready = () => {
        const doc = el.contentDocument;
        if (doc?.body?.dataset.ready === "1") {
          finish(() => resolve(doc));
          return true;
        }
        return false;
      };
      const timer = setTimeout(
        () => finish(() => reject(new Error("preview frame unavailable"))),
        5000
      );
      if (ready()) return;
      // 注意：srcdoc 尚未載入時 contentDocument 會是已完成的 about:blank，
      // 不能把它誤判成「載入完成卻沒有 ready 標記」；只有 srcdoc 文件本身已完成才失敗
      const initialDoc = el.contentDocument;
      if (
        initialDoc &&
        initialDoc.URL !== "about:blank" &&
        initialDoc.readyState === "complete"
      ) {
        finish(() => reject(new Error("preview frame unavailable")));
        return;
      }
      el.addEventListener(
        "load",
        () => {
          if (!ready()) finish(() => reject(new Error("preview frame unavailable")));
        },
        { once: true }
      );
    });
  }

  onMount(() => {
    if (!scroller || !frame) return;
    const scrollEl: HTMLDivElement = scroller;
    const el: HTMLIFrameElement = frame;
    let disposed = false;
    let resizeObserver: ResizeObserver | null = null;
    let destroyPreviewer: (() => void) | null = null;
    let layoutRaf = 0;
    let content: HTMLDivElement | null = null;
    const spinnerTimer = setTimeout(() => {
      if (!disposed) spinnerVisible = true;
    }, 200);
    let scale = 1;
    let updateVisible: () => void = () => {};
    const timers: ReturnType<typeof setTimeout>[] = [];

    function layout() {
      if (disposed || !content) return;
      const contentW = content.offsetWidth;
      const contentH = content.offsetHeight;
      if (!contentW || !contentH) return;
      const ratioY = scrollEl.scrollHeight > 0 ? scrollEl.scrollTop / scrollEl.scrollHeight : 0;
      const ratioX = scrollEl.scrollWidth > 0 ? scrollEl.scrollLeft / scrollEl.scrollWidth : 0;
      const available = scrollEl.clientWidth;
      scale = Math.min(1, available / contentW) * zoom;
      const scaledW = Math.ceil(contentW * scale);
      const frameW = Math.max(available, scaledW);
      content.style.transform = `translateX(${Math.floor((frameW - scaledW) / 2)}px) scale(${scale})`;
      el.style.width = `${frameW}px`;
      el.style.height = `${Math.ceil(contentH * scale)}px`;
      scrollEl.scrollTop = ratioY * scrollEl.scrollHeight;
      scrollEl.scrollLeft = ratioX * scrollEl.scrollWidth;
      updateVisible();
    }

    const onWheel = (event: WheelEvent) => {
      handleZoomWheel(event, zoom, (value) => (zoom = value));
    };
    const onScroll = () => updateVisible();
    scrollEl.addEventListener("wheel", onWheel, { passive: false });
    scrollEl.addEventListener("scroll", onScroll, { passive: true });

    (async () => {
      try {
        const doc = await waitForFrame(el);
        if (disposed) return;
        interceptLinks(doc, (dest) => {
          // iframe 本身不捲動，座標即為縮放後在 iframe 內的位置
          const top = el.offsetTop + dest.getBoundingClientRect().top - 8;
          scrollEl.scrollTo({ top: Math.max(0, top), behavior: "smooth" });
        });
        doc.addEventListener("wheel", onWheel, { passive: false });
        content = doc.createElement("div");
        content.id = "content";
        doc.body.appendChild(content);

        if (kind === "docx") {
          // docx-preview 沒有分段渲染能力，只能整份渲染
          const { renderAsync } = await import("docx-preview");
          if (disposed) return;
          // docx-preview 渲染前會清空樣式容器，給它專用的節點，避免基礎樣式被刪
          const styleHost = doc.createElement("div");
          doc.body.insertBefore(styleHost, content);
          await renderAsync(bytes.buffer, content, styleHost, {
            inWrapper: true,
            breakPages: true,
            useBase64URL: true,
            ignoreLastRenderedPageBreak: true,
          });
        } else {
          const { init } = await import("pptx-preview");
          if (disposed) return;
          // 只解析不渲染，之後依捲動位置逐張把投影片畫到各自的佔位區塊
          const previewer = init(doc.createElement("div"), { width: SLIDE_WIDTH, mode: "list" });
          destroyPreviewer = () => previewer.destroy();
          await previewer.load(bytes.buffer);
          if (disposed) return;
          const renderer = previewer.htmlRender;
          const slideHeight = renderer.renderPort.height;
          const count = previewer.slideCount ?? 0;
          slideCount = count;

          const slots: HTMLDivElement[] = [];
          for (let i = 0; i < count; i++) {
            const slot = doc.createElement("div");
            slot.className = "pptx-slide";
            slot.style.height = `${slideHeight}px`;
            content.appendChild(slot);
            slots.push(slot);
          }

          const done = new Set<number>();
          const queue: number[] = [];
          let draining = false;

          const drain = () => {
            if (disposed) return;
            const index = queue.shift();
            if (index === undefined) {
              draining = false;
              return;
            }
            if (!done.has(index)) {
              done.add(index);
              try {
                renderer.wrapper = slots[index];
                renderer.renderSlide(index);
              } catch (err) {
                console.warn("pptx slide render failed", index, err);
              }
            }
            requestAnimationFrame(drain);
          };

          updateVisible = () => {
            if (disposed || scale <= 0) return;
            const screen = scrollEl.clientHeight / scale;
            const top = (scrollEl.scrollTop - el.offsetTop) / scale - screen;
            const bottom = top + screen * 3;
            const step = slideHeight + SLIDE_GAP;
            const first = Math.max(0, Math.floor(top / step));
            const last = Math.min(count - 1, Math.floor(bottom / step));
            for (let i = first; i <= last; i++) {
              if (!done.has(i) && !queue.includes(i)) queue.push(i);
            }
            if (!draining && queue.length > 0) {
              draining = true;
              requestAnimationFrame(drain);
            }
          };
        }

        if (disposed) return;
        relayout = layout;
        layout();
        clearTimeout(spinnerTimer);
        spinnerVisible = false;
        rendering = false;
        // 圖片解碼後高度可能變動，稍後再量一次
        timers.push(setTimeout(layout, 300), setTimeout(layout, 1200));
        // 在 ResizeObserver 回呼內同步改尺寸會觸發 loop 警告，延到下一幀再排版
        resizeObserver = new ResizeObserver(() => {
          if (disposed || layoutRaf) return;
          layoutRaf = requestAnimationFrame(() => {
            layoutRaf = 0;
            layout();
          });
        });
        resizeObserver.observe(scrollEl);
      } catch (err) {
        if (!disposed) onError(err);
      }
    })();

    return () => {
      disposed = true;
      relayout = null;
      clearTimeout(spinnerTimer);
      for (const timer of timers) clearTimeout(timer);
      scrollEl.removeEventListener("wheel", onWheel);
      scrollEl.removeEventListener("scroll", onScroll);
      if (layoutRaf) cancelAnimationFrame(layoutRaf);
      resizeObserver?.disconnect();
      destroyPreviewer?.();
    };
  });
</script>

<ZoomBar bind:zoom fitMode>
  {#snippet info()}
    {#if kind === "pptx" && slideCount > 0}{$t("dialog.previewSlides", { values: { count: slideCount } })}{/if}
  {/snippet}
</ZoomBar>
<div class="sandbox-scroll" bind:this={scroller}>
  {#if rendering && spinnerVisible}
    <div class="sandbox-state">
      <span class="spinner"></span>
      <span>{$t("dialog.previewLoading")}</span>
    </div>
  {/if}
  <iframe
    bind:this={frame}
    class:hidden={rendering}
    title={$t("dialog.previewTitle")}
    sandbox="allow-same-origin"
    referrerpolicy="no-referrer"
    srcdoc={FRAME_DOC}
  ></iframe>
</div>

<style>
  .sandbox-scroll {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    scrollbar-gutter: stable;
    background: #ffffff;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .sandbox-state {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: #6b7280;
    font-size: 12.5px;
  }

  iframe {
    display: block;
    width: 100%;
    height: 120px;
    border: 0;
    background: #ffffff;
  }

  iframe.hidden {
    visibility: hidden;
  }
</style>
