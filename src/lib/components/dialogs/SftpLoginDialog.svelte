<script lang="ts">
  import { untrack } from "svelte";
  import { t } from "svelte-i18n";
  import { get } from "svelte/store";
  import { open } from "@tauri-apps/plugin-dialog";
  import { app } from "$lib/state/app.svelte";
  import type { SftpAuthMethod } from "$lib/types";
  import Modal from "../Modal.svelte";

  let {
    title,
    username: initialUsername,
    authMethod: initialAuthMethod,
    keyPath: initialKeyPath,
    rememberPassword: initialRemember,
    confirmLabel,
  }: {
    title: string;
    username: string;
    authMethod: SftpAuthMethod;
    keyPath: string;
    rememberPassword: boolean;
    confirmLabel?: string;
  } = $props();

  let username = $state(untrack(() => initialUsername));
  let authMethod = $state<SftpAuthMethod>(untrack(() => initialAuthMethod));
  let password = $state("");
  let keyPath = $state(untrack(() => initialKeyPath));
  let rememberPassword = $state(untrack(() => initialRemember));
  let usernameInput = $state<HTMLInputElement | null>(null);
  let passwordInput = $state<HTMLInputElement | null>(null);
  let keyPathInput = $state<HTMLInputElement | null>(null);

  $effect(() => {
    if (untrack(() => username).trim().length === 0 && usernameInput) {
      usernameInput.focus();
      return;
    }
    if (authMethod === "password" && passwordInput) {
      passwordInput.focus();
    } else if (authMethod === "key" && keyPathInput) {
      keyPathInput.focus();
    }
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

  const canSubmit = $derived(
    username.trim().length > 0 &&
      (authMethod === "key" || password.length > 0)
  );

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!canSubmit) return;
    app.resolveSftpLogin({
      username: username.trim(),
      authMethod,
      password: authMethod === "password" ? password : "",
      keyPath: authMethod === "key" ? keyPath.trim() : "",
      rememberPassword: authMethod === "password" ? rememberPassword : false,
    });
  }
</script>

<Modal {title} onClose={() => app.resolveSftpLogin(null)} width="460px">
  <form onsubmit={submit}>
    <div class="form-field">
      <label class="field-label" for="sftp-username">{$t("dialog.usernameLabel")}</label>
      <input
        id="sftp-username"
        bind:this={usernameInput}
        class="text-input"
        type="text"
        bind:value={username}
        placeholder={$t("dialog.sftpUsernamePlaceholder")}
        spellcheck="false"
        autocomplete="username"
      />
    </div>

    <div class="form-field">
      <label class="field-label" for="sftp-auth-method">{$t("dialog.sftpAuthMethod")}</label>
      <select id="sftp-auth-method" class="text-input" bind:value={authMethod}>
        <option value="password">{$t("dialog.sftpAuthPassword")}</option>
        <option value="key">{$t("dialog.sftpAuthKey")}</option>
      </select>
    </div>

    {#if authMethod === "password"}
      <div class="form-field">
        <label class="field-label" for="sftp-password">{$t("dialog.passwordLabel")}</label>
        <input
          id="sftp-password"
          bind:this={passwordInput}
          class="text-input"
          type="password"
          bind:value={password}
          placeholder={$t("dialog.sftpPasswordPlaceholder")}
          spellcheck="false"
          autocomplete="current-password"
        />
      </div>
      <div class="form-field">
        <label class="check-row">
          <input type="checkbox" bind:checked={rememberPassword} />
          <span>{$t("dialog.sftpRememberPassword")}</span>
        </label>
        <p class="hint">{$t("dialog.sftpRememberHint")}</p>
      </div>
    {:else}
      <div class="form-field">
        <label class="field-label" for="sftp-key-path">{$t("dialog.sftpKeyPath")}</label>
        <div class="key-row">
          <input
            id="sftp-key-path"
            bind:this={keyPathInput}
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

    <div class="dialog-actions">
      <button type="button" class="btn" onclick={() => app.resolveSftpLogin(null)}>
        {$t("common.cancel")}
      </button>
      <button type="submit" class="btn primary" disabled={!canSubmit}>
        {confirmLabel ?? $t("dialog.networkConnect")}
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
