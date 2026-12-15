<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  let {
    title,
    message,
    confirmLabel,
    danger,
  }: {
    title: string;
    message: string;
    confirmLabel?: string;
    danger?: boolean;
  } = $props();
</script>

<Modal {title} onClose={() => app.resolveConfirm(false)} width="420px">
  <div class="dialog-lead">
    <span class="dialog-icon" class:danger={danger}>
      <Icon name={danger ? "alert" : "info"} size={19} />
    </span>
    <p class="dialog-message">{message}</p>
  </div>
  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.resolveConfirm(false)}>
      {$t("common.cancel")}
    </button>
    <button
      type="button"
      class="btn {danger ? 'danger' : 'primary'}"
      onclick={() => app.resolveConfirm(true)}
    >
      {confirmLabel ?? $t("dialog.confirmDefault")}
    </button>
  </div>
</Modal>
