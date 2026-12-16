<script lang="ts">
  import { t } from "svelte-i18n";
  import { get } from "svelte/store";
  import { api, toAppError } from "$lib/api";
  import { translateError, type TranslationValues } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { Failure } from "$lib/types";
  import Modal from "../Modal.svelte";

  let { paths }: { paths: string[] } = $props();

  type LoadedItem = {
    path: string;
    name: string;
    isDir: boolean;
    mode: number;
  };

  type LoadFailure = {
    path: string;
    message: string;
  };

  const ROWS = [
    { labelKey: "dialog.permissionOwner", bits: [0o400, 0o200, 0o100] },
    { labelKey: "dialog.permissionGroup", bits: [0o040, 0o020, 0o010] },
    { labelKey: "dialog.permissionOther", bits: [0o004, 0o002, 0o001] },
  ];
  const COLS = [
    "dialog.permissionRead",
    "dialog.permissionWrite",
    "dialog.permissionExecute",
  ];

  const tr = (key: string, values?: TranslationValues): string =>
    get(t)(key, values ? { values } : undefined);

  const translate = (
    key: string,
    options?: { values?: TranslationValues }
  ): string => get(t)(key, options ? { values: options.values } : undefined);

  function errorText(err: unknown): string {
    return translateError(toAppError(err), translate);
  }

  function formatOctal(value: number): string {
    return (value & 0o777).toString(8).padStart(3, "0");
  }

  function symbolic(value: number, prefix: string): string {
    const ch = (bit: number, letter: string) =>
      (value & bit) !== 0 ? letter : "-";
    return `${prefix}${ch(0o400, "r")}${ch(0o200, "w")}${ch(0o100, "x")}${ch(0o040, "r")}${ch(0o020, "w")}${ch(0o010, "x")}${ch(0o004, "r")}${ch(0o002, "w")}${ch(0o001, "x")}`;
  }

  function indeterminate(node: HTMLInputElement, value: boolean) {
    node.indeterminate = value;
    return {
      update(next: boolean) {
        node.indeterminate = next;
      },
    };
  }

  let loading = $state(true);
  let items = $state<LoadedItem[]>([]);
  let loadFailures = $state<LoadFailure[]>([]);

  let initialMode = $state(0);
  let mode = $state(0);
  let mixedMask = $state(0);
  let initialMixed = $state(false);
  let octalText = $state("000");
  let octalInvalid = $state(false);

  let applying = $state(false);
  let applyError = $state<string | null>(null);
  let failures = $state<Failure[]>([]);
  let partialMessage = $state<string | null>(null);

  let loadSeq = 0;
  let loadedKey: string | null = null;
  let disposed = false;

  $effect(() => {
    return () => {
      disposed = true;
    };
  });

  async function load(list: string[]) {
    const seq = ++loadSeq;
    loading = true;
    items = [];
    loadFailures = [];
    applyError = null;
    failures = [];
    partialMessage = null;

    const settled = await Promise.allSettled(
      list.map((path) => api.getFileInfo(path))
    );
    if (seq !== loadSeq) return;

    const loaded: LoadedItem[] = [];
    const failed: LoadFailure[] = [];
    settled.forEach((result, index) => {
      const path = list[index];
      if (result.status === "fulfilled") {
        const info = result.value;
        const parsed = info.mode ? parseInt(info.mode, 8) : Number.NaN;
        if (Number.isFinite(parsed)) {
          loaded.push({
            path,
            name: info.name,
            isDir: info.isDir,
            mode: parsed & 0o777,
          });
          return;
        }
        failed.push({ path, message: tr("dialog.permissionModeUnavailable") });
        return;
      }
      failed.push({ path, message: errorText(result.reason) });
    });

    items = loaded;
    loadFailures = failed;
    loading = false;

    if (loaded.length > 0) {
      const first = loaded[0].mode;
      let diff = 0;
      for (const item of loaded) diff |= item.mode ^ first;
      initialMode = first;
      mode = first;
      mixedMask = diff & 0o777;
      initialMixed = mixedMask !== 0;
      octalText = initialMixed ? "" : formatOctal(first);
      octalInvalid = false;
    }
  }

  $effect(() => {
    const key = paths.join("\n");
    if (key !== loadedKey) {
      loadedKey = key;
      void load([...paths]);
    }
  });

  function retryLoad() {
    void load([...paths]);
  }

  const typePrefix = $derived(
    items.length > 0 && items.every((item) => item.isDir)
      ? "d"
      : items.length > 0 && items.every((item) => !item.isDir)
        ? "-"
        : "?"
  );

  const currentSymbolic = $derived(
    initialMixed ? tr("dialog.permissionMixed") : symbolic(initialMode, typePrefix)
  );
  const currentOctal = $derived(
    initialMixed ? tr("dialog.permissionMixed") : formatOctal(initialMode)
  );
  const targetSymbolic = $derived(
    mixedMask === 0 ? symbolic(mode, typePrefix) : "—"
  );
  const targetOctal = $derived(
    mixedMask === 0 ? formatOctal(mode) : "—"
  );

  const canApply = $derived(
    !loading &&
      !applying &&
      !octalInvalid &&
      items.length > 0 &&
      loadFailures.length === 0 &&
      mixedMask === 0 &&
      (initialMixed || (mode & 0o777) !== initialMode)
  );

  function setBit(bit: number, enabled: boolean) {
    mode = enabled ? (mode | bit) & 0o777 : mode & ~bit & 0o777;
    mixedMask = mixedMask & ~bit;
    octalText = mixedMask !== 0 ? "" : formatOctal(mode);
    octalInvalid = false;
    failures = [];
    partialMessage = null;
    applyError = null;
  }

  function bitChecked(bit: number): boolean {
    return (mixedMask & bit) === 0 && (mode & bit) !== 0;
  }

  function onBitChange(bit: number, event: Event) {
    setBit(bit, (event.currentTarget as HTMLInputElement).checked);
  }

  function onOctalInput(event: Event) {
    const raw = (event.currentTarget as HTMLInputElement).value.trim();
    octalText = raw;
    if (!/^[0-7]{1,3}$/.test(raw)) {
      octalInvalid = true;
      return;
    }
    octalInvalid = false;
    mode = parseInt(raw, 8) & 0o777;
    mixedMask = 0;
    failures = [];
    partialMessage = null;
    applyError = null;
  }

  function onOctalBlur() {
    if (octalInvalid) {
      octalText = mixedMask !== 0 ? "" : formatOctal(mode);
      octalInvalid = false;
    } else if (octalText !== "") {
      octalText = formatOctal(mode);
    }
  }

  function failureErrorText(failure: Failure): string {
    return translateError({ code: failure.code, message: failure.message }, translate);
  }

  async function apply() {
    if (!canApply || applying) return;
    applying = true;
    applyError = null;
    failures = [];
    partialMessage = null;
    try {
      const target = mode & 0o777;
      const result = await api.setFilePermissions(
        items.map((item) => item.path),
        target
      );
      if (result.failed.length === 0) {
        const count = result.succeeded.length;
        if (!disposed) app.closeDialog();
        app.toast("success", tr("toast.permissionsChanged", { count }));
        return;
      }
      if (disposed) return;
      failures = result.failed;
      partialMessage = tr("dialog.permissionPartialFailure", {
        succeeded: result.succeeded.length,
        failed: result.failed.length,
      });
    } catch (err) {
      applyError = errorText(err);
    } finally {
      applying = false;
    }
  }
</script>

<Modal title={$t("dialog.permissionsTitle")} onClose={() => app.closeDialog()} width="520px">
  {#if loading}
    <div class="loading-row"><span class="spinner"></span> {$t("common.loading")}</div>
  {:else if items.length === 0}
    <p class="dialog-message error-text">{$t("dialog.permissionLoadFailed")}</p>
    {#if loadFailures.length > 0}
      <ul class="failure-list">
        {#each loadFailures as failure (failure.path)}
          <li>
            <span class="fail-path">{failure.path}</span>
            <span class="fail-msg">{failure.message}</span>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="dialog-actions">
      <button type="button" class="btn" onclick={() => app.closeDialog()}>
        {$t("common.close")}
      </button>
      <button type="button" class="btn primary" onclick={retryLoad}>
        {$t("dialog.permissionRetry")}
      </button>
    </div>
  {:else}
    <div class="target">
      {#if items.length === 1}
        <div class="target-name">{items[0].name}</div>
        <div class="target-path">{items[0].path}</div>
      {:else}
        <div class="target-name">
          {$t("dialog.permissionMultipleItems", { values: { count: items.length } })}
        </div>
      {/if}
    </div>

    {#if loadFailures.length > 0}
      <div class="notice-box">
        <p>{$t("dialog.permissionLoadFailed")}</p>
        <p class="notice-hint">{$t("dialog.permissionLoadFailedHint")}</p>
        <ul class="failure-list">
          {#each loadFailures as failure (failure.path)}
            <li>
              <span class="fail-path">{failure.path}</span>
              <span class="fail-msg">{failure.message}</span>
            </li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if initialMixed}
      <p class="mixed-hint">{$t("dialog.permissionMixedHint")}</p>
    {/if}

    <table class="perm-table">
      <thead>
        <tr>
          <th></th>
          {#each COLS as colKey}
            <th>{$t(colKey)}</th>
          {/each}
        </tr>
      </thead>
      <tbody>
        {#each ROWS as row (row.labelKey)}
          <tr>
            <th scope="row">{$t(row.labelKey)}</th>
            {#each row.bits as bit, index (bit)}
              <td>
                <label class="perm-cell">
                  <input
                    type="checkbox"
                    checked={bitChecked(bit)}
                    use:indeterminate={(mixedMask & bit) !== 0}
                    onchange={(event) => onBitChange(bit, event)}
                    aria-label={`${$t(row.labelKey)} ${$t(COLS[index])}`}
                    disabled={applying}
                  />
                </label>
              </td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>

    <div class="summary-row">
      <div class="form-field octal-field">
        <label class="field-label" for="perm-octal">{$t("dialog.permissionOctal")}</label>
        <input
          id="perm-octal"
          class="text-input mono"
          class:invalid={octalInvalid}
          type="text"
          inputmode="numeric"
          maxlength="3"
          value={octalText}
          oninput={onOctalInput}
          onblur={onOctalBlur}
          spellcheck="false"
          autocomplete="off"
          disabled={applying}
        />
      </div>
      <div class="preview">
        <div class="preview-row">
          <span class="preview-label">{$t("dialog.permissionCurrent")}</span>
          <span class="mono">{currentSymbolic} ({currentOctal})</span>
        </div>
        <div class="preview-row">
          <span class="preview-label">{$t("dialog.permissionAfter")}</span>
          <span class="mono">{targetSymbolic} ({targetOctal})</span>
        </div>
      </div>
    </div>

    {#if mixedMask !== 0}
      <p class="hint unresolved-hint">{$t("dialog.permissionUnresolvedHint")}</p>
    {/if}

    {#if applyError}
      <p class="dialog-message error-text">{applyError}</p>
    {/if}

    {#if failures.length > 0}
      <div class="notice-box error-box">
        {#if partialMessage}
          <p>{partialMessage}</p>
        {/if}
        <ul class="failure-list">
          {#each failures as failure (failure.path)}
            <li>
              <span class="fail-path">{failure.path}</span>
              <span class="fail-msg">{failureErrorText(failure)}</span>
            </li>
          {/each}
        </ul>
      </div>
    {/if}

    <div class="dialog-actions">
      <button type="button" class="btn" onclick={() => app.closeDialog()}>
        {$t("common.cancel")}
      </button>
      <button type="button" class="btn primary" onclick={apply} disabled={!canApply}>
        {applying ? $t("common.loading") : $t("common.apply")}
      </button>
    </div>
  {/if}
</Modal>

<style>
  .loading-row {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-muted);
    padding: 12px 0;
  }

  .target {
    margin-bottom: 12px;
  }

  .target-name {
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
    word-break: break-all;
  }

  .target-path {
    margin-top: 3px;
    font-size: 11.5px;
    font-family: var(--font-mono);
    color: var(--text-faint);
    word-break: break-all;
  }

  .mixed-hint {
    margin: 0 0 8px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .unresolved-hint {
    margin: -4px 0 8px;
  }

  .perm-table {
    width: 100%;
    border-collapse: collapse;
    margin: 8px 0 14px;
    font-size: 13px;
  }

  .perm-table thead th {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-faint);
    padding: 4px 6px 6px;
  }

  .perm-table tbody th {
    text-align: left;
    font-weight: 600;
    color: var(--text-muted);
    padding: 6px 8px;
  }

  .perm-table td {
    text-align: center;
    padding: 0;
  }

  .perm-cell {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 8px;
    cursor: pointer;
  }

  .perm-cell:has(input:disabled) {
    cursor: default;
  }

  .perm-table tbody tr {
    border-top: 1px solid var(--border);
  }

  .perm-table input[type="checkbox"] {
    width: 16px;
    height: 16px;
    accent-color: var(--accent);
    cursor: pointer;
  }

  .perm-table input[type="checkbox"]:disabled {
    cursor: default;
  }

  .summary-row {
    display: flex;
    gap: 16px;
    align-items: flex-start;
    margin-bottom: 8px;
  }

  .octal-field {
    width: 110px;
    flex: none;
    margin-bottom: 0;
  }

  .text-input.mono {
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .text-input.invalid {
    border-color: var(--danger);
  }

  .preview {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-top: 22px;
  }

  .preview-row {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;
  }

  .preview-label {
    color: var(--text-faint);
    flex: none;
  }

  .mono {
    font-family: var(--font-mono);
    font-size: 12px;
    word-break: break-all;
  }

  .notice-box {
    margin: 8px 0 12px;
    padding: 8px 10px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    background: var(--warning-soft);
    font-size: 12px;
  }

  .notice-box p {
    margin: 0 0 4px;
    color: var(--warning);
  }

  .notice-box .notice-hint {
    color: var(--text-muted);
  }

  .notice-box.error-box {
    background: var(--danger-soft);
  }

  .notice-box.error-box p {
    color: var(--danger);
  }

  .failure-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 120px;
    overflow: auto;
  }

  .failure-list li {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .fail-path {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-muted);
    word-break: break-all;
  }

  .fail-msg {
    font-size: 11.5px;
    color: var(--danger);
  }

  .error-text {
    color: var(--danger);
  }
</style>
