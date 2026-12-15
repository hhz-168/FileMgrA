<script lang="ts">
  import Icon from "./Icon.svelte";

  let {
    title,
    onClose,
    children,
    width = "480px",
  }: {
    title: string;
    onClose?: () => void;
    children: import("svelte").Snippet;
    width?: string;
  } = $props();

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.stopPropagation();
      onClose?.();
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class="backdrop"
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget) onClose?.();
  }}
>
  <div class="modal" style="width: {width}" role="dialog" aria-modal="true" aria-label={title}>
    <header class="modal-header">
      <h2>{title}</h2>
      <button type="button" class="icon-btn" onclick={() => onClose?.()} aria-label="close">
        <Icon name="x" size={16} />
      </button>
    </header>
    <div class="modal-body">
      {@render children()}
    </div>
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
