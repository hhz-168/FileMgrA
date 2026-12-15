<script lang="ts">
  import { untrack } from "svelte";

  let {
    name,
    onCommit,
    onCancel,
    class: className = "",
  }: {
    name: string;
    onCommit: (value: string) => Promise<boolean> | boolean;
    onCancel: () => void;
    class?: string;
  } = $props();

  let inputEl = $state<HTMLInputElement | null>(null);
  let value = $state(untrack(() => name));
  let finished = false;
  let committing = false;

  $effect(() => {
    const el = inputEl;
    if (!el) return;
    el.focus();
    const dot = name.lastIndexOf(".");
    const end = dot > 0 ? dot : name.length;
    el.setSelectionRange(0, end);
  });

  async function commit() {
    if (finished || committing) return;
    const trimmed = value.trim();
    if (!trimmed || trimmed === name) {
      finished = true;
      onCancel();
      return;
    }
    committing = true;
    const ok = await onCommit(trimmed);
    committing = false;
    if (ok) finished = true;
  }

  function cancel() {
    if (finished) return;
    finished = true;
    onCancel();
  }
</script>

<input
  bind:this={inputEl}
  class="rename-input {className}"
  bind:value
  spellcheck="false"
  autocomplete="off"
  onclick={(event) => event.stopPropagation()}
  onmousedown={(event) => event.stopPropagation()}
  ondblclick={(event) => event.stopPropagation()}
  onkeydown={(event) => {
    event.stopPropagation();
    if (event.key === "Enter") {
      event.preventDefault();
      void commit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      cancel();
    }
  }}
  onblur={() => {
    if (!finished && !committing) void commit();
  }}
/>

<style>
  .rename-input {
    width: 100%;
    min-width: 0;
    height: 23px;
    padding: 0 5px;
    border: 1px solid var(--accent);
    border-radius: 4px;
    background: var(--bg-panel);
    color: var(--text);
    font-size: 13px;
    outline: none;
    box-shadow: 0 0 0 2px var(--accent-soft);
  }
</style>
