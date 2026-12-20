<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import { api } from "$lib/api";
  import { app } from "$lib/state/app.svelte";
  import { handleZoomWheel } from "$lib/preview/zoom";
  import DocToolbar from "./DocToolbar.svelte";

  let {
    kind,
    bytes,
    path,
    onError,
  }: {
    kind: "docx" | "pptx";
    bytes: Uint8Array<ArrayBuffer>;
    path: string;
    onError: (err: unknown) => void;
  } = $props();

  const SLIDE_WIDTH = 960;
  const SLIDE_GAP = 10;
  const HIT_CLASS = "doc-search-hit";

  type SandboxApi = {
    jumpToPage: (page: number) => void;
    search: (query: string) => void;
    clearSearch: () => void;
    nextMatch: () => void;
    prevMatch: () => void;
  };

  // 文件內容來自不受信任的檔案：iframe 不給 allow-scripts，連結裡的 javascript: 不會執行，
  // 也無法存取主視窗的 Tauri IPC。捲動與縮放都由外層處理，iframe 本身不捲動。
  const FRAME_DOC = `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;overflow:hidden;background:#fff;color:#111827;font-family:system-ui,sans-serif}
#content{position:absolute;left:0;top:0;width:max-content;padding:8px;transform-origin:0 0}
.docx-wrapper{background:transparent!important;padding:0!important}
.docx-wrapper>section.docx{margin:0 0 12px!important;box-shadow:0 1px 4px rgba(0,0,0,.15)!important}
.pptx-slide{position:relative;width:${SLIDE_WIDTH}px;margin:0 0 ${SLIDE_GAP}px;background:#fff;overflow:hidden;box-shadow:0 1px 4px rgba(0,0,0,.18)}
.pptx-preview-slide-wrapper{margin:0!important}
mark.${HIT_CLASS}{background:rgba(255,213,0,.55);color:inherit;border-radius:2px}
mark.${HIT_CLASS}.current{background:#fb923c;box-shadow:0 0 0 1px rgba(234,88,12,.55)}
</style></head><body data-ready="1"></body></html>`;

  let scroller = $state<HTMLDivElement | null>(null);
  let frame = $state<HTMLIFrameElement | null>(null);
  let rendering = $state(true);
  let spinnerVisible = $state(false);
  let pageTotal = $state(0);
  let currentPage = $state(1);
  let zoom = $state(1);
  let rotation = $state(0);
  let sidebarOpen = $state(false);
  let searchOpen = $state(false);
  let searchQuery = $state("");
  let searchTotal = $state(0);
  let searchIndex = $state(0);
  let searchBusy = $state(false);

  let relayout: (() => void) | null = null;
  let docApi: SandboxApi | null = null;
  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  const searchCountLabel = $derived.by(() => {
    if (!searchQuery.trim()) return "";
    if (searchBusy) return "…";
    if (searchTotal === 0) return $t("dialog.previewSearchNoResults");
    return $t("dialog.previewPageOf", {
      values: { current: searchIndex, total: searchTotal },
    });
  });

  $effect(() => {
    void zoom;
    void rotation;
    untrack(() => relayout?.());
  });

  function handleSearchInput(value: string) {
    searchQuery = value;
    searchMatchesReset();
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
    if (!value.trim()) {
      docApi?.clearSearch();
      searchBusy = false;
      return;
    }
    searchBusy = true;
    const query = value;
    searchTimer = setTimeout(() => {
      searchTimer = null;
      searchBusy = false;
      docApi?.search(query);
    }, 160);
  }

  function searchMatchesReset() {
    searchTotal = 0;
    searchIndex = 0;
  }

  function handleSearchKeydown(event: KeyboardEvent) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
    const query = searchQuery.trim();
    if (!query) return;
    if (searchTotal === 0 || searchBusy) {
      searchBusy = false;
      docApi?.search(query);
    } else if (event.shiftKey) {
      docApi?.prevMatch();
    } else {
      docApi?.nextMatch();
    }
  }

  function closeSearch() {
    if (searchTimer) {
      clearTimeout(searchTimer);
      searchTimer = null;
    }
    searchOpen = false;
    searchQuery = "";
    searchBusy = false;
    searchMatchesReset();
    docApi?.clearSearch();
  }

  function jumpPage(page: number) {
    docApi?.jumpToPage(page);
  }

  async function copySelection() {
    const text =
      frame?.contentDocument?.getSelection()?.toString() || window.getSelection()?.toString() || "";
    if (!text) return;
    try {
      await writeText(text);
      app.toast("success", $t("toast.copiedText"));
    } catch (err) {
      app.errorToast(err);
    }
  }

  async function printDoc() {
    try {
      await api.printFile(path);
    } catch (err) {
      app.errorToast(err);
    }
  }

  function openExternal() {
    void app.openDefault(path);
  }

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
      if (initialDoc && initialDoc.URL !== "about:blank" && initialDoc.readyState === "complete") {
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
    let frameDoc: Document | null = null;
    let slots: HTMLDivElement[] = [];
    let sections: HTMLElement[] = [];
    let realDocxSections: HTMLElement[] = [];
    let virtualMarkers: HTMLElement[] = [];
    let renderAllSlides: (() => void) | null = null;
    const spinnerTimer = setTimeout(() => {
      if (!disposed) spinnerVisible = true;
    }, 200);
    let scale = 1;
    let updateVisible: () => void = () => {};
    const timers: ReturnType<typeof setTimeout>[] = [];

    const hitMarks: HTMLElement[] = [];
    let activeHit = -1;

    function normRotation() {
      return ((rotation % 360) + 360) % 360;
    }

    function pageNodes(): HTMLElement[] {
      return kind === "pptx" ? slots : sections;
    }

    function scrollElementIntoView(target: Element, smooth: boolean) {
      const rect = target.getBoundingClientRect();
      const rot = normRotation();
      const behavior: ScrollBehavior = smooth ? "smooth" : "auto";
      if (rot === 90 || rot === 270) {
        const left = el.offsetLeft + rect.left - scrollEl.clientWidth * 0.35;
        scrollEl.scrollTo({ left: Math.max(0, left), behavior });
      } else {
        const top = el.offsetTop + rect.top - scrollEl.clientHeight * 0.3;
        scrollEl.scrollTo({ top: Math.max(0, top), behavior });
      }
    }

    function jumpToPage(page: number) {
      const nodes = pageNodes();
      if (nodes.length === 0) return;
      const clamped = Math.max(1, Math.min(nodes.length, Math.round(page)));
      currentPage = clamped;
      const rect = nodes[clamped - 1].getBoundingClientRect();
      const rot = normRotation();
      if (rot === 90 || rot === 270) {
        scrollEl.scrollTo({
          left: Math.max(0, el.offsetLeft + rect.left - 12),
          behavior: "auto",
        });
      } else {
        scrollEl.scrollTo({
          top: Math.max(0, el.offsetTop + rect.top - 12),
          behavior: "auto",
        });
      }
    }

    function updateCurrentPage() {
      const nodes = pageNodes();
      if (nodes.length === 0) return;
      const rot = normRotation();
      const horizontal = rot === 90 || rot === 270;
      const probe = horizontal
        ? scrollEl.scrollLeft - el.offsetLeft + scrollEl.clientWidth * 0.35
        : scrollEl.scrollTop - el.offsetTop + scrollEl.clientHeight * 0.35;
      let found = currentPage;
      let matched = false;
      for (let i = 0; i < nodes.length; i++) {
        const rect = nodes[i].getBoundingClientRect();
        if (horizontal ? rect.left <= probe && rect.right >= probe : rect.top <= probe && rect.bottom >= probe) {
          found = i + 1;
          matched = true;
          break;
        }
      }
      if (!matched) {
        // 探測點落在頁面間距或範圍外時，退回最接近的頁面
        let best = 0;
        let bestDist = Number.POSITIVE_INFINITY;
        for (let i = 0; i < nodes.length; i++) {
          const rect = nodes[i].getBoundingClientRect();
          const dist = horizontal
            ? Math.abs((rect.left + rect.right) / 2 - probe)
            : Math.abs((rect.top + rect.bottom) / 2 - probe);
          if (dist < bestDist) {
            bestDist = dist;
            best = i;
          }
        }
        found = best + 1;
      }
      if (found !== currentPage) currentPage = found;
    }

    function layout() {
      if (disposed || !content) return;
      const contentW = content.offsetWidth;
      const contentH = content.offsetHeight;
      if (!contentW || !contentH) return;
      const ratioY = scrollEl.scrollHeight > 0 ? scrollEl.scrollTop / scrollEl.scrollHeight : 0;
      const ratioX = scrollEl.scrollWidth > 0 ? scrollEl.scrollLeft / scrollEl.scrollWidth : 0;
      const available = scrollEl.clientWidth;
      const rot = normRotation();
      const rotated = rot === 90 || rot === 270;
      const fitW = rotated ? contentH : contentW;
      scale = Math.min(1, available / fitW) * zoom;
      const scaledW = Math.ceil(contentW * scale);
      const scaledH = Math.ceil(contentH * scale);
      const visualW = rotated ? scaledH : scaledW;
      const visualH = rotated ? scaledW : scaledH;
      const frameW = Math.max(available, visualW);
      let tx = 0;
      let ty = 0;
      if (rot === 90) {
        tx = scaledH;
      } else if (rot === 180) {
        tx = scaledW;
        ty = scaledH;
      } else if (rot === 270) {
        ty = scaledW;
      }
      tx += Math.floor((frameW - visualW) / 2);
      content.style.transform = `translate(${tx}px, ${ty}px) rotate(${rot}deg) scale(${scale})`;
      el.style.width = `${frameW}px`;
      el.style.height = `${Math.max(1, Math.ceil(visualH))}px`;
      scrollEl.scrollTop = ratioY * scrollEl.scrollHeight;
      scrollEl.scrollLeft = ratioX * scrollEl.scrollWidth;
      updateCurrentPage();
      updateVisible();
    }

    // docx-preview 只認分頁標記，不會量測內容高度；遇到沒有標記但實際超過一頁的文件，
    // 用實際渲染高度估算虛擬頁數，讓頁碼與跳頁仍可運作。
    function rebuildDocxPages() {
      if (disposed || kind !== "docx" || !content || !frameDoc) return;
      for (const marker of virtualMarkers) marker.remove();
      virtualMarkers.length = 0;
      const pages: HTMLElement[] = [];
      for (const section of realDocxSections) {
        if (!section.isConnected) continue;
        const minHeight = Number.parseFloat(getComputedStyle(section).minHeight);
        const sectionHeight = section.offsetHeight;
        const pageHeight = Number.isFinite(minHeight) && minHeight > 0 ? minHeight : sectionHeight;
        const count =
          pageHeight > 0 && sectionHeight > pageHeight * 1.2
            ? Math.max(1, Math.ceil((sectionHeight - 2) / pageHeight))
            : 1;
        if (count === 1) {
          pages.push(section);
          continue;
        }
        for (let i = 0; i < count; i++) {
          const marker = frameDoc.createElement("div");
          marker.style.cssText = `position:absolute;left:0;top:${section.offsetTop + Math.round(i * pageHeight)}px;width:1px;height:1px;pointer-events:none;visibility:hidden;`;
          content.appendChild(marker);
          virtualMarkers.push(marker);
          pages.push(marker);
        }
      }
      if (pages.length === 0) {
        pageTotal = 1;
        return;
      }
      sections = pages;
      pageTotal = pages.length;
      if (currentPage > pages.length) currentPage = pages.length;
    }

    function clearHighlights() {
      if (!frameDoc || !content) return;
      for (const mark of Array.from(content.querySelectorAll(`mark.${HIT_CLASS}`))) {
        const parent = mark.parentNode;
        if (!parent) continue;
        parent.replaceChild(frameDoc.createTextNode(mark.textContent ?? ""), mark);
        parent.normalize();
      }
      hitMarks.length = 0;
      activeHit = -1;
    }

    function focusHit(index: number, scroll: boolean) {
      if (hitMarks.length === 0) {
        activeHit = -1;
        searchIndex = 0;
        return;
      }
      const clamped = ((index % hitMarks.length) + hitMarks.length) % hitMarks.length;
      hitMarks.forEach((mark, i) => mark.classList.toggle("current", i === clamped));
      activeHit = clamped;
      searchIndex = clamped + 1;
      if (scroll) scrollElementIntoView(hitMarks[clamped], true);
    }

    function performSearch(query: string) {
      clearHighlights();
      const needle = query.trim().toLowerCase();
      if (!needle || !content || !frameDoc) {
        searchTotal = 0;
        searchIndex = 0;
        return;
      }
      // 投影片採延遲渲染，搜尋前先把全部投影片畫出來才能搜尋完整內容
      renderAllSlides?.();
      const doc = frameDoc;
      const root = content;
      const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      const textNodes: Text[] = [];
      while (walker.nextNode()) {
        const node = walker.currentNode as Text;
        const tag = node.parentElement?.tagName;
        if (tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT") continue;
        if (!node.nodeValue?.trim()) continue;
        textNodes.push(node);
      }
      const MAX_HITS = 500;
      for (const node of textNodes) {
        if (hitMarks.length >= MAX_HITS) break;
        const text = node.nodeValue ?? "";
        const lower = text.toLowerCase();
        let at = lower.indexOf(needle);
        if (at === -1) continue;
        const positions: number[] = [];
        while (at !== -1 && hitMarks.length + positions.length < MAX_HITS) {
          positions.push(at);
          at = lower.indexOf(needle, at + needle.length);
        }
        const created: HTMLElement[] = [];
        // 由後往前標記，前面符合項目的位移才不會被後面插入的 mark 打亂
        for (let i = positions.length - 1; i >= 0; i--) {
          const start = positions[i];
          const end = start + needle.length;
          try {
            const range = doc.createRange();
            range.setStart(node, start);
            range.setEnd(node, end);
            const mark = doc.createElement("mark");
            mark.className = HIT_CLASS;
            range.surroundContents(mark);
            created.push(mark);
          } catch {
            // 無法標記時略過該項目
          }
        }
        created.reverse();
        hitMarks.push(...created);
      }
      searchTotal = hitMarks.length;
      searchIndex = hitMarks.length ? 1 : 0;
      activeHit = hitMarks.length ? 0 : -1;
      if (hitMarks.length > 0) focusHit(0, false);
    }

    function nextHit() {
      if (hitMarks.length === 0) return;
      focusHit(activeHit + 1, true);
    }

    function prevHit() {
      if (hitMarks.length === 0) return;
      focusHit(activeHit - 1, true);
    }

    const onWheel = (event: WheelEvent) => {
      handleZoomWheel(event, zoom, (value) => (zoom = value));
    };
    const onScroll = () => {
      updateCurrentPage();
      updateVisible();
    };
    scrollEl.addEventListener("wheel", onWheel, { passive: false });
    scrollEl.addEventListener("scroll", onScroll, { passive: true });

    docApi = {
      jumpToPage,
      search: performSearch,
      clearSearch: () => {
        clearHighlights();
        searchTotal = 0;
        searchIndex = 0;
      },
      nextMatch: nextHit,
      prevMatch: prevHit,
    };

    (async () => {
      try {
        const doc = await waitForFrame(el);
        if (disposed) return;
        frameDoc = doc;
        interceptLinks(doc, (dest) => scrollElementIntoView(dest, true));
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
            // docx-preview 只在文件含有分頁標記時才換頁；Word 存檔寫入的是
            // lastRenderedPageBreak，必須關閉忽略選項才能還原多頁
            ignoreLastRenderedPageBreak: false,
          });
          if (disposed) return;
          realDocxSections = Array.from(
            content.querySelectorAll<HTMLElement>("section.docx, .docx-wrapper > section")
          );
          rebuildDocxPages();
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
          pageTotal = count;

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

          renderAllSlides = () => {
            if (disposed) return;
            for (let i = 0; i < count; i++) {
              if (done.has(i)) continue;
              done.add(i);
              try {
                renderer.wrapper = slots[i];
                renderer.renderSlide(i);
              } catch (err) {
                console.warn("pptx slide render failed", i, err);
              }
            }
            queue.length = 0;
          };

          updateVisible = () => {
            if (disposed || slots.length === 0) return;
            const rot = normRotation();
            const horizontal = rot === 90 || rot === 270;
            const viewStart = horizontal
              ? scrollEl.scrollLeft - el.offsetLeft
              : scrollEl.scrollTop - el.offsetTop;
            const viewSize = horizontal ? scrollEl.clientWidth : scrollEl.clientHeight;
            const lo = viewStart - viewSize;
            const hi = viewStart + viewSize * 2;
            for (let i = 0; i < count; i++) {
              if (done.has(i) || queue.includes(i)) continue;
              const rect = slots[i].getBoundingClientRect();
              const start = horizontal ? rect.left : rect.top;
              const end = horizontal ? rect.right : rect.bottom;
              if (end >= lo && start <= hi) queue.push(i);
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
        timers.push(
          setTimeout(() => {
            if (disposed) return;
            if (kind === "docx") rebuildDocxPages();
            layout();
          }, 300),
          setTimeout(() => {
            if (disposed) return;
            if (kind === "docx") rebuildDocxPages();
            layout();
          }, 1200)
        );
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
      docApi = null;
      renderAllSlides = null;
      realDocxSections = [];
      virtualMarkers = [];
      sections = [];
      clearHighlights();
      hitMarks.length = 0;
      if (searchTimer) {
        clearTimeout(searchTimer);
        searchTimer = null;
      }
      clearTimeout(spinnerTimer);
      for (const timer of timers) clearTimeout(timer);
      scrollEl.removeEventListener("wheel", onWheel);
      scrollEl.removeEventListener("scroll", onScroll);
      frameDoc?.removeEventListener("wheel", onWheel);
      if (layoutRaf) cancelAnimationFrame(layoutRaf);
      resizeObserver?.disconnect();
      destroyPreviewer?.();
    };
  });
</script>

<div class="doc-root">
  <DocToolbar
    bind:sidebarOpen
    bind:zoom
    bind:rotation
    currentPage={currentPage}
    totalPages={pageTotal}
    canRotate
    bind:searchOpen
    bind:searchQuery
    searchCount={searchCountLabel}
    searchDisabled={rendering || pageTotal === 0}
    pagesPanelLabel={kind === "pptx" ? $t("dialog.previewSlidesPanel") : $t("dialog.previewPagesPanel")}
    onPageJump={jumpPage}
    onCopy={copySelection}
    onSearchInput={handleSearchInput}
    onSearchKeydown={handleSearchKeydown}
    onPrevMatch={() => docApi?.prevMatch()}
    onNextMatch={() => docApi?.nextMatch()}
    onCloseSearch={closeSearch}
    onPrint={printDoc}
    onOpenExternal={openExternal}
  />
  <div class="doc-body">
    {#if sidebarOpen}
      <aside
        class="doc-sidebar"
        aria-label={kind === "pptx" ? $t("dialog.previewSlidesPanel") : $t("dialog.previewPagesPanel")}
      >
        {#each Array.from({ length: pageTotal }, (_, index) => index + 1) as page (page)}
          <button
            type="button"
            class="page-thumb"
            class:active={page === currentPage}
            onclick={() => jumpPage(page)}
          >
            {kind === "pptx"
              ? $t("dialog.previewSlideLabel", { values: { page } })
              : $t("dialog.previewPageLabel", { values: { page } })}
          </button>
        {/each}
      </aside>
    {/if}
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
  </div>
</div>

<style>
  .doc-root {
    display: flex;
    flex: 1;
    min-height: 0;
    flex-direction: column;
  }

  .doc-body {
    display: flex;
    flex: 1;
    min-height: 0;
    gap: 8px;
  }

  .doc-sidebar {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 2px;
    width: 112px;
    padding: 6px;
    overflow-y: auto;
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .page-thumb {
    flex: none;
    padding: 5px 8px;
    border-radius: 5px;
    background: transparent;
    color: var(--text-muted);
    font-size: 11.5px;
    text-align: left;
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

  .sandbox-scroll {
    position: relative;
    flex: 1;
    min-width: 0;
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
