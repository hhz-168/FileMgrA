<script lang="ts">
  import { onMount, tick } from "svelte";
  import { t } from "svelte-i18n";
  import Icon from "./Icon.svelte";

  let {
    title,
    onClose,
    children,
    width = "480px",
    resizable = false,
    blur = true,
  }: {
    title: string;
    onClose?: () => void;
    children: import("svelte").Snippet;
    width?: string;
    resizable?: boolean;
    /** 背景是否模糊；預設模糊，設定對話框傳 false 保持背景清晰 */
    blur?: boolean;
  } = $props();

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.stopPropagation();
      onClose?.();
    }
  }

  let modalEl = $state<HTMLDivElement | null>(null);
  let pinned = $state<{ left: number; top: number; width: number; height: number } | null>(null);

  const FOCUSABLE =
    'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

  function focusableInModal(): HTMLElement[] {
    if (!modalEl) return [];
    return Array.from(modalEl.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
      (el) => el.offsetParent !== null || el === document.activeElement
    );
  }

  // 對話框開啟時把焦點移入內容區，關閉時還原到原本聚焦的元素
  onMount(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    void tick().then(() => {
      if (!modalEl) return;
      const body = modalEl.querySelector<HTMLElement>(".modal-body");
      const bodyFocusable = body
        ? Array.from(body.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
            (el) => el.offsetParent !== null
          )
        : [];
      const target = bodyFocusable[0] ?? focusableInModal()[0] ?? modalEl;
      target.focus();
    });
    return () => {
      if (opener && opener.isConnected) opener.focus();
    };
  });

  function trapFocus(event: KeyboardEvent) {
    if (event.key !== "Tab") return;
    const focusables = focusableInModal();
    if (focusables.length === 0) {
      event.preventDefault();
      modalEl?.focus();
      return;
    }
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    const active = document.activeElement;
    if (!modalEl?.contains(active)) {
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
      return;
    }
    if (event.shiftKey && active === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  // 置中的視窗直接改寬高會往兩側長；拖曳時先釘住目前左上角，右下角才會跟著游標
  function startResize(event: PointerEvent) {
    if (event.button !== 0 || !modalEl) return;
    event.preventDefault();
    event.stopPropagation();
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const rect = modalEl.getBoundingClientRect();
    const startX = event.clientX;
    const startY = event.clientY;
    pinned = { left: rect.left, top: rect.top, width: rect.width, height: rect.height };

    const onMove = (ev: PointerEvent) => {
      if (!pinned) return;
      pinned = {
        ...pinned,
        width: Math.max(360, Math.min(window.innerWidth - rect.left - 8, rect.width + ev.clientX - startX)),
        height: Math.max(260, Math.min(window.innerHeight - rect.top - 8, rect.height + ev.clientY - startY)),
      };
    };
    const onUp = () => {
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
      handle.removeEventListener("lostpointercapture", onUp);
      document.body.classList.remove("resizing-preview");
    };
    document.body.classList.add("resizing-preview");
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", onUp);
    handle.addEventListener("pointercancel", onUp);
    handle.addEventListener("lostpointercapture", onUp);
  }

  const modalStyle = $derived(
    pinned
      ? `position: fixed; left: ${pinned.left}px; top: ${pinned.top}px; width: ${pinned.width}px; height: ${pinned.height}px; max-width: none; max-height: none; animation: none`
      : `width: ${width}`
  );
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class="backdrop"
  class:no-blur={!blur}
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget) onClose?.();
  }}
>
  <div
    class="modal"
    class:resizable
    style={modalStyle}
    bind:this={modalEl}
    role="dialog"
    aria-modal="true"
    aria-label={title}
    tabindex="-1"
    onkeydown={trapFocus}
  >
    <header class="modal-header">
      <h2>{title}</h2>
      <button
        type="button"
        class="icon-btn"
        onclick={() => onClose?.()}
        aria-label={$t("common.close")}
        title={$t("common.close")}
      >
        <Icon name="x" size={16} />
      </button>
    </header>
    <div class="modal-body">
      {@render children()}
    </div>
    {#if resizable}
      <div
        class="resize-grip"
        role="presentation"
        onpointerdown={startResize}
        ondblclick={() => (pinned = null)}
      ></div>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    background: rgba(10, 15, 25, 0.42);
    backdrop-filter: blur(3px);
    animation: fade-in 140ms ease;
  }

  .backdrop.no-blur {
    backdrop-filter: none;
  }

  .modal {
    display: flex;
    flex-direction: column;
    max-width: calc(100vw - 48px);
    max-height: calc(100vh - 64px);
    background: var(--bg-panel);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-lg);
    overflow: hidden;
    outline: none;
    animation: pop-in 160ms cubic-bezier(0.2, 0.9, 0.3, 1.1);
  }

  .modal-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px 12px 18px;
    border-bottom: 1px solid var(--border);
  }

  .modal-header h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }

  .modal-body {
    padding: 16px 18px 18px;
    overflow-y: auto;
    min-height: 0;
  }

  .modal.resizable {
    position: relative;
    min-width: 360px;
    min-height: 260px;
  }

  .modal.resizable .modal-body {
    flex: 1;
    display: flex;
    flex-direction: column;
  }

  .resize-grip {
    position: absolute;
    right: 0;
    bottom: 0;
    width: 16px;
    height: 16px;
    cursor: nwse-resize;
    touch-action: none;
    background: linear-gradient(
      135deg,
      transparent 0 55%,
      var(--border-strong) 55% 62%,
      transparent 62% 72%,
      var(--border-strong) 72% 79%,
      transparent 79%
    );
  }

  @keyframes fade-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @keyframes pop-in {
    from {
      opacity: 0;
      transform: translateY(6px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }
</style>
