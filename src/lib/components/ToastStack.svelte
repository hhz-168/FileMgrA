<script lang="ts">
  import { app } from "$lib/state/app.svelte";
  import Icon from "./Icon.svelte";

  function iconFor(kind: string): string {
    if (kind === "success") return "check";
    if (kind === "error") return "alert";
    return "info";
  }
</script>

<div class="toast-stack" aria-live="polite">
  {#each app.toasts as toast (toast.id)}
    <div class="toast {toast.kind}" role="status">
      <span class="toast-icon"><Icon name={iconFor(toast.kind)} size={15} /></span>
      <span class="toast-message">{toast.message}</span>
      <button
        type="button"
        class="toast-close"
        onclick={() => app.dismissToast(toast.id)}
        aria-label="close"
      >
        <Icon name="x" size={13} />
      </button>
    </div>
  {/each}
</div>

<style>
  .toast-stack {
    position: fixed;
    top: calc(var(--topbar-height) + 12px);
    right: 14px;
    z-index: 1100;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 380px;
    pointer-events: none;
  }

  .toast {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 10px 12px;
    background: var(--bg-panel);
    border: 1px solid var(--border);
    border-left: 3px solid var(--accent);
    border-radius: var(--radius);
    box-shadow: var(--shadow-md);
    font-size: 13px;
    pointer-events: auto;
    animation: toast-in 180ms cubic-bezier(0.2, 0.9, 0.3, 1.1);
  }

  .toast.success {
    border-left-color: var(--success);
  }
  .toast.error {
    border-left-color: var(--danger);
  }

  .toast-icon {
    margin-top: 1px;
    color: var(--accent);
    flex: none;
  }
  .toast.success .toast-icon {
    color: var(--success);
  }
  .toast.error .toast-icon {
    color: var(--danger);
  }

  .toast-message {
    flex: 1;
    min-width: 0;
    word-break: break-word;
  }

  .toast-close {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    border-radius: 5px;
    color: var(--text-faint);
  }
  .toast-close:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateX(14px);
    }
    to {
      opacity: 1;
      transform: translateX(0);
    }
  }
</style>
