<script lang="ts">
  import { untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import type { NetworkLocation } from "$lib/types";
  import Modal from "../Modal.svelte";

  let { editing }: { editing: NetworkLocation | null } = $props();

  let kind = $state<"smb" | "webdav" | "sftp">(untrack(() => editing?.kind ?? "smb"));
  let name = $state(untrack(() => editing?.name ?? ""));
  let address = $state(untrack(() => editing?.address ?? ""));
  let username = $state(untrack(() => editing?.username ?? ""));
  let saving = $state(false);
  let addressInput = $state<HTMLInputElement | null>(null);

  $effect(() => {
    if (addressInput) addressInput.focus();
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!address.trim() || saving) return;
    saving = true;
    const ok = await app.saveNetworkLocation({
      id: editing?.id ?? null,
      name: name.trim(),
      kind,
      address: address.trim(),
      username: username.trim() || null,
    });
    saving = false;
    if (ok) app.closeDialog();
  }
</script>

<Modal
  title={editing ? $t("dialog.networkEdit") : $t("dialog.networkAdd")}
  onClose={() => app.closeDialog()}
  width="500px"
>
  <form onsubmit={save}>
    <div class="form-field">
      <label class="field-label" for="network-kind">{$t("dialog.networkKind")}</label>
      <select id="network-kind" class="text-input" bind:value={kind}>
        <option value="smb">{$t("dialog.networkSmb")}</option>
        <option value="webdav">{$t("dialog.networkWebdav")}</option>
        <option value="sftp">{$t("dialog.networkSftp")}</option>
      </select>
    </div>
    <div class="form-field">
      <label class="field-label" for="network-name">{$t("dialog.networkName")}</label>
      <input
        id="network-name"
        class="text-input"
        type="text"
        bind:value={name}
        placeholder={$t("dialog.networkNamePlaceholder")}
        spellcheck="false"
        autocomplete="off"
      />
    </div>
    <div class="form-field">
      <label class="field-label" for="network-address">{$t("dialog.networkAddress")}</label>
      <input
        id="network-address"
        bind:this={addressInput}
        class="text-input mono"
        type="text"
        bind:value={address}
        placeholder={kind === "smb"
          ? $t("dialog.networkSmbPlaceholder")
          : kind === "sftp"
            ? $t("dialog.networkSftpPlaceholder")
            : $t("dialog.networkWebdavPlaceholder")}
        spellcheck="false"
        autocomplete="off"
      />
    </div>
    <div class="form-field">
      <label class="field-label" for="network-user">{$t("dialog.networkUsername")}</label>
      <input
        id="network-user"
        class="text-input"
        type="text"
        bind:value={username}
        spellcheck="false"
        autocomplete="off"
      />
      <p class="hint">{$t("dialog.networkCredentialHint")}</p>
    </div>
    <div class="dialog-actions">
      <button type="button" class="btn" onclick={() => app.closeDialog()}>
        {$t("common.cancel")}
      </button>
      <button type="submit" class="btn primary" disabled={saving || !address.trim()}>
        {$t("common.save")}
      </button>
    </div>
  </form>
</Modal>

<style>
  select.text-input {
    appearance: none;
    padding-right: 28px;
    background-image: linear-gradient(45deg, transparent 50%, var(--text-muted) 50%),
      linear-gradient(135deg, var(--text-muted) 50%, transparent 50%);
    background-position:
      calc(100% - 14px) 14px,
      calc(100% - 9px) 14px;
    background-size:
      5px 5px,
      5px 5px;
    background-repeat: no-repeat;
  }

  .text-input.mono {
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
