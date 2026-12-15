<script lang="ts">
  import { untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import Modal from "../Modal.svelte";

  let {
    title,
    initial,
    placeholder,
    confirmLabel,
  }: {
    title: string;
    initial: string;
    placeholder?: string;
    confirmLabel?: string;
  } = $props();

  let value = $state(untrack(() => initial));
  let input = $state<HTMLInputElement | null>(null);

  $effect(() => {
    if (input) {
      input.focus();
      const dot = initial.lastIndexOf(".");
      if (dot > 0) input.setSelectionRange(0, dot);
      else input.select();
    }
  });

  function submit(event: SubmitEvent) {
    event.preventDefault();
    submitValue();
  }

  function submitValue() {
    const trimmed = value.trim();
    if (!trimmed) return;
    app.resolvePrompt(trimmed);
  }
</script>

<Modal {title} onClose={() => app.resolvePrompt(null)} width="420px">
  <form onsubmit={submit}>
    <div class="form-field">
      <label class="field-label" for="prompt-input">{$t("dialog.namePlaceholder")}</label>
      <input
        id="prompt-input"
        bind:this={input}
        class="text-input"
        type="text"
        bind:value
        {placeholder}
        spellcheck="false"
        autocomplete="off"
      />
    </div>
    <div class="dialog-actions">
      <button type="button" class="btn" onclick={() => app.resolvePrompt(null)}>
        {$t("common.cancel")}
      </button>
      <button type="submit" class="btn primary" disabled={!value.trim()}>
        {confirmLabel ?? $t("common.ok")}
      </button>
    </div>
  </form>
</Modal>
