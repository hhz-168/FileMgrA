<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { t } from "svelte-i18n";
  import { writeText } from "@tauri-apps/plugin-clipboard-manager";
  import { api, toAppError, type PhoneShareInfo, type PhoneShareStatus } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError } from "$lib/types";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  let { path }: { path: string } = $props();

  let info = $state<PhoneShareInfo | null>(null);
  let status = $state<PhoneShareStatus | null>(null);
  let error = $state<AppError | null>(null);
  let loading = $state(true);
  let selectedIp = $state("");
  let qrSvg = $state<string | null>(null);
  let copied = $state(false);
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let stopped = false;
  let destroyed = false;
  let startSeq = 0;
  let addressSeq = 0;

  const url = $derived(
    info && selectedIp
      ? `http://${selectedIp}:${info.port}/s/${info.token}/phone`
      : ""
  );

  async function start() {
    const seq = ++startSeq;
    loading = true;
    error = null;
    try {
      const started = await api.startPhoneShare(path, app.locale);
      if (destroyed || seq !== startSeq) {
        // 視窗已關閉或已有更新的 start：關掉這個 session，不留背景分享。
        await api.stopPhoneShare().catch(() => {});
        return;
      }
      info = started;
      selectedIp = info.defaultIp ?? info.addresses[0]?.ip ?? "";
      qrSvg = info.qrSvg;
      await refreshStatus();
    } catch (err) {
      if (!destroyed && seq === startSeq) error = toAppError(err);
    } finally {
      if (!destroyed && seq === startSeq) loading = false;
    }
  }

  async function refreshStatus() {
    try {
      status = await api.phoneShareStatus();
    } catch {
      // status polling is best-effort
    }
  }

  async function onAddressChange(event: Event) {
    selectedIp = (event.currentTarget as HTMLSelectElement).value;
    copied = false;
    const seq = ++addressSeq;
    const ip = selectedIp;
    try {
      const svg = await api.phoneShareQr(ip);
      if (!destroyed && seq === addressSeq && selectedIp === ip) qrSvg = svg;
    } catch {
      if (!destroyed && seq === addressSeq) qrSvg = null;
    }
  }

  async function copyUrl() {
    if (!url) return;
    try {
      await writeText(url);
    } catch {
      try {
        await navigator.clipboard.writeText(url);
      } catch {
        return;
      }
    }
    copied = true;
    setTimeout(() => (copied = false), 2000);
  }

  function close() {
    app.closeDialog();
  }

  onMount(() => {
    void start();
    pollTimer = setInterval(() => void refreshStatus(), 2000);
  });

  onDestroy(() => {
    destroyed = true;
    startSeq++;
    addressSeq++;
    if (pollTimer) clearInterval(pollTimer);
    // 關閉視窗即停止分享，連結立即失效。
    if (!stopped) {
      stopped = true;
      void api.stopPhoneShare().catch(() => {});
    }
  });
</script>

<Modal title={$t("dialog.phoneShareTitle")} onClose={close} width="440px">
  <div class="phone-share">
    <div class="folder-row">
      <Icon name="folder" size={16} />
      <div class="folder-text">
        <span class="folder-label">{$t("dialog.phoneShareFolder")}</span>
        <span class="folder-path" title={path}>{path}</span>
      </div>
    </div>

    {#if loading}
      <div class="state">
        <span class="spinner"></span>
        <span>{$t("dialog.phoneShareStarting")}</span>
      </div>
    {:else if error}
      <div class="state error" role="alert">
        <Icon name="alert" size={20} />
        <span>{$t("dialog.phoneShareFailed")}：{translateError(error, $t)}</span>
        <button type="button" class="btn" onclick={() => void start()}>
          {$t("dialog.fileUsersRetry")}
        </button>
      </div>
    {:else if info}
      {#if info.addresses.length === 0}
        <div class="state error" role="alert">
          <Icon name="alert" size={20} />
          <span>{$t("dialog.phoneShareNoAddress")}</span>
        </div>
      {:else}
        <p class="hint">{$t("dialog.phoneShareScanHint")}</p>
        {#if qrSvg}
          <div class="qr" aria-label="QR Code">
            <!-- QR SVG 由後端 qrcode crate 產生，內容只有分享網址 -->
            {@html qrSvg}
          </div>
        {/if}
        <label class="field">
          <span>{$t("dialog.phoneShareAddress")}</span>
          <select class="text-input" value={selectedIp} onchange={onAddressChange}>
            {#each info.addresses as address (address.ip)}
              <option value={address.ip}>
                {address.ip} · {address.interfaceName}{address.isVpnLike
                  ? ` (${$t("dialog.phoneShareAddressVpn")})`
                  : ""}
              </option>
            {/each}
          </select>
        </label>
        <div class="url-row">
          <input class="text-input url-input" type="text" readonly value={url} />
          <button type="button" class="btn" onclick={() => void copyUrl()}>
            {copied ? $t("dialog.phoneShareCopied") : $t("dialog.phoneShareCopyUrl")}
          </button>
        </div>
        <p class="status">
          {#if status && status.requests > 0}
            {$t("dialog.phoneShareStatus", {
              values: {
                requests: status.requests,
                downloads: status.downloads,
                uploads: status.uploads,
              },
            })}
          {:else}
            {$t("dialog.phoneShareWaiting")}
          {/if}
        </p>
      {/if}
    {/if}

    <p class="warning">
      <Icon name="alert" size={14} />
      <span>{$t("dialog.phoneShareWarning")}</span>
    </p>
  </div>

  <div class="dialog-actions">
    <button type="button" class="btn danger" onclick={close}>
      {$t("dialog.phoneShareStop")}
    </button>
  </div>
</Modal>

<style>
  .phone-share {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .folder-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .folder-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .folder-label {
    font-size: 11px;
    color: var(--text-muted);
  }
  .folder-path {
    font-size: 13px;
    font-weight: 550;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hint {
    margin: 0;
    font-size: 13px;
    color: var(--text-muted);
    text-align: center;
  }
  .qr {
    display: flex;
    justify-content: center;
    padding: 12px;
    background: #fff;
    border-radius: var(--radius);
    border: 1px solid var(--border);
  }
  .qr :global(svg) {
    width: 220px;
    height: 220px;
    display: block;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--text-muted);
  }
  .url-row {
    display: flex;
    gap: 8px;
  }
  .url-input {
    flex: 1;
    min-width: 0;
    font-size: 12px;
  }
  .status {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
    text-align: center;
  }
  .warning {
    display: flex;
    gap: 6px;
    margin: 0;
    padding: 10px;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }
  .state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 24px 0;
    color: var(--text-muted);
    font-size: 13px;
    text-align: center;
  }
  .state.error {
    color: var(--danger, #c0392b);
  }
</style>
