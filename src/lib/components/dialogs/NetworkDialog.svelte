<script lang="ts">
  import { untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { get } from "svelte/store";
  import { open } from "@tauri-apps/plugin-dialog";
  import { app } from "$lib/state/app.svelte";
  import type { NetworkLocation, SftpAuthMethod } from "$lib/types";
  import Modal from "../Modal.svelte";

  let { editing }: { editing: NetworkLocation | null } = $props();

  let kind = $state<"smb" | "webdav" | "sftp">(untrack(() => editing?.kind ?? "smb"));
  let name = $state(untrack(() => editing?.name ?? ""));
  let address = $state(untrack(() => editing?.address ?? ""));
  let username = $state(untrack(() => editing?.username ?? ""));
  let authMethod = $state<SftpAuthMethod>(
    untrack(() =>
      editing?.authMethod === "key" || (!editing?.authMethod && editing?.keyPath)
        ? "key"
        : "password"
    )
  );
  let keyPath = $state(untrack(() => editing?.keyPath ?? ""));
  let rememberPassword = $state(untrack(() => editing?.rememberPassword === true));
  let saving = $state(false);
  let addressInput = $state<HTMLInputElement | null>(null);

  const windows =
    typeof navigator !== "undefined" &&
    (/Win/i.test(navigator.platform || "") || /Windows/i.test(navigator.userAgent || ""));
  // Windows SMB 只能使用目前 Windows 登入身分或憑證管理員，不需要使用者名稱欄位；
  // SFTP／WebDAV 與 macOS／Linux 的 SMB 會實際使用此欄位。
  const showUsername = $derived(kind !== "smb" || !windows);

  $effect(() => {
    if (addressInput) addressInput.focus();
  });

  async function pickKeyFile() {
    try {
      const selected = await open({
        multiple: false,
        directory: false,
        title: get(t)("dialog.sftpKeyPickTitle"),
      });
      if (typeof selected === "string") {
        keyPath = selected;
      }
    } catch {
      // 使用者取消或無法開啟對話框
    }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!address.trim() || saving) return;
    saving = true;
    const isSftp = kind === "sftp";
    const ok = await app.saveNetworkLocation({
      id: editing?.id ?? null,
      name: name.trim(),
      kind,
      address: address.trim(),
      username: showUsername ? username.trim() || null : null,
      authMethod: isSftp ? authMethod : null,
      keyPath: isSftp && authMethod === "key" ? keyPath.trim() || null : null,
      rememberPassword: isSftp && authMethod === "password" ? rememberPassword : false,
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
      {#if kind === "smb" && windows}
        <p class="hint">{$t("dialog.networkSmbWindowsHint")}</p>
      {/if}
    </div>
    {#if showUsername}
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
        <p class="hint">
          {kind === "sftp"
            ? $t("dialog.networkSftpUsernameHint")
            : $t("dialog.networkCredentialHint")}
        </p>
      </div>
    {/if}
    {#if kind === "sftp"}
      <div class="form-field">
        <label class="field-label" for="network-sftp-auth">{$t("dialog.sftpAuthMethod")}</label>
        <select id="network-sftp-auth" class="text-input" bind:value={authMethod}>
          <option value="password">{$t("dialog.sftpAuthPassword")}</option>
          <option value="key">{$t("dialog.sftpAuthKey")}</option>
        </select>
      </div>
      {#if authMethod === "password"}
        <div class="form-field">
          <label class="check-row">
            <input type="checkbox" bind:checked={rememberPassword} />
            <span>{$t("dialog.sftpRememberPassword")}</span>
          </label>
          <p class="hint">{$t("dialog.sftpRememberConfigHint")}</p>
        </div>
      {:else}
        <div class="form-field">
          <label class="field-label" for="network-sftp-key">{$t("dialog.sftpKeyPath")}</label>
          <div class="key-row">
            <input
              id="network-sftp-key"
              class="text-input mono"
              type="text"
              bind:value={keyPath}
              placeholder={$t("dialog.sftpKeyPathPlaceholder")}
              spellcheck="false"
              autocomplete="off"
            />
            <button type="button" class="btn" onclick={pickKeyFile}>
              {$t("dialog.sftpKeyBrowse")}
            </button>
          </div>
          <p class="hint">{$t("dialog.sftpKeyHint")}</p>
        </div>
      {/if}
    {/if}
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

  .check-row {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--text);
    cursor: pointer;
  }

  .check-row input {
    accent-color: var(--accent);
  }

  .key-row {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .key-row .text-input {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
