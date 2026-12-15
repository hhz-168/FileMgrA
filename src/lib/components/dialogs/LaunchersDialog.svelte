<script lang="ts">
  import { t } from "svelte-i18n";
  import { open } from "@tauri-apps/plugin-dialog";
  import { app } from "$lib/state/app.svelte";
  import type { Launcher } from "$lib/types";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);

  let formOpen = $state(false);
  let editingId = $state<string | null>(null);
  let formName = $state("");
  let formProgram = $state("");
  let formArgs = $state("{path}");
  let saving = $state(false);
  let confirmingId = $state<string | null>(null);
  let nameInput = $state<HTMLInputElement | null>(null);

  const builtins = $derived(app.launchers.filter((launcher) => launcher.builtin));
  const customs = $derived(app.launchers.filter((launcher) => !launcher.builtin));

  $effect(() => {
    if (formOpen && nameInput) nameInput.focus();
  });

  function tokensToText(args: string[]): string {
    return args
      .map((arg) => (/\s/.test(arg) ? `"${arg.replace(/"/g, '\\"')}"` : arg))
      .join(" ");
  }

  function parseArgs(text: string): string[] {
    const out: string[] = [];
    let current = "";
    let quote: string | null = null;
    let hasContent = false;
    for (const ch of text) {
      if (quote) {
        if (ch === quote) {
          quote = null;
        } else {
          current += ch;
        }
        continue;
      }
      if (ch === '"' || ch === "'") {
        quote = ch;
        hasContent = true;
        continue;
      }
      if (/\s/.test(ch)) {
        if (current || hasContent) {
          out.push(current);
          current = "";
          hasContent = false;
        }
        continue;
      }
      current += ch;
      hasContent = true;
    }
    if (current || hasContent) out.push(current);
    return out;
  }

  function startAdd() {
    editingId = null;
    formName = "";
    formProgram = "";
    formArgs = "{path}";
    formOpen = true;
  }

  function startEdit(launcher: Launcher) {
    editingId = launcher.id;
    formName = launcher.name;
    formProgram = launcher.program;
    formArgs = tokensToText(launcher.args.length > 0 ? launcher.args : ["{path}"]);
    formOpen = true;
    confirmingId = null;
  }

  function cancelForm() {
    formOpen = false;
    editingId = null;
  }

  async function saveForm(event: SubmitEvent) {
    event.preventDefault();
    if (!formName.trim() || !formProgram.trim() || saving) return;
    saving = true;
    const ok = await app.saveLauncher({
      id: editingId,
      name: formName.trim(),
      program: formProgram.trim(),
      args: parseArgs(formArgs),
      icon: null,
    });
    saving = false;
    if (ok) cancelForm();
  }

  async function pickProgram(kind: "file" | "directory") {
    try {
      const selected = await open({
        multiple: false,
        directory: kind === "directory",
        title: $t("dialog.launcherPickProgram"),
      });
      if (typeof selected === "string") {
        formProgram = selected;
      }
    } catch {
      // 使用者取消或無法開啟對話框
    }
  }

  async function removeLauncher(launcher: Launcher) {
    if (confirmingId !== launcher.id) {
      confirmingId = launcher.id;
      return;
    }
    confirmingId = null;
    await app.deleteLauncher(launcher.id);
  }
</script>

<Modal title={$t("dialog.launchersTitle")} onClose={() => app.closeDialog()} width="640px">
  <section class="group">
    <h3>{$t("dialog.launcherBuiltinGroup")}</h3>
    <div class="launcher-list">
      {#each builtins as launcher (launcher.id)}
        <div class="launcher-row">
          <span class="launcher-icon">
            <Icon name={launcher.icon ?? (launcher.kind === "terminal" ? "terminal" : "code")} size={17} />
          </span>
          <div class="launcher-main">
            <div class="launcher-title">
              <span class="name">{launcher.name}</span>
              <span class="badge">{$t("dialog.launcherBuiltin")}</span>
              {#if launcher.available}
                <span class="badge success">{$t("dialog.launcherAvailable")}</span>
              {:else}
                <span class="badge danger">{$t("dialog.launcherUnavailable")}</span>
              {/if}
            </div>
            {#if launcher.program}
              <div class="program" title={launcher.program}>{launcher.program}</div>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  </section>

  <section class="group">
    <div class="group-head">
      <h3>{$t("dialog.launcherCustomGroup")}</h3>
      <button type="button" class="btn small primary" onclick={startAdd}>
        <Icon name="plus" size={14} />
        {$t("dialog.launcherAdd")}
      </button>
    </div>

    {#if customs.length === 0}
      <p class="hint empty">{$t("dialog.launcherEmpty")}</p>
    {:else}
      <div class="launcher-list">
        {#each customs as launcher (launcher.id)}
          <div class="launcher-row custom-row">
            <span class="launcher-icon">
              <Icon name={launcher.icon ?? "rocket"} size={17} />
            </span>
            <div class="launcher-main">
              <div class="launcher-title">
                <span class="name">{launcher.name}</span>
                <span class="badge accent">{$t("dialog.launcherCustom")}</span>
                {#if launcher.available}
                  <span class="badge success">{$t("dialog.launcherAvailable")}</span>
                {:else}
                  <span class="badge danger">{$t("dialog.launcherUnavailable")}</span>
                {/if}
              </div>
              <div class="program" title={launcher.program}>
                {launcher.program} {launcher.args.join(" ")}
              </div>
              {#if confirmingId === launcher.id}
                <div class="inline-confirm">
                  <span>{$t("dialog.launcherDeleteConfirm", { values: { name: launcher.name } })}</span>
                  <button
                    type="button"
                    class="btn small danger"
                    onclick={() => void removeLauncher(launcher)}
                  >
                    {$t("common.delete")}
                  </button>
                  <button type="button" class="btn small" onclick={() => (confirmingId = null)}>
                    {$t("common.cancel")}
                  </button>
                </div>
              {/if}
            </div>
            <div class="row-actions">
              <button
                type="button"
                class="icon-btn small"
                title={$t("common.edit")}
                aria-label={$t("common.edit")}
                onclick={() => startEdit(launcher)}
              >
                <Icon name="edit" size={15} />
              </button>
              <button
                type="button"
                class="icon-btn small danger"
                title={$t("common.delete")}
                aria-label={$t("common.delete")}
                onclick={() => void removeLauncher(launcher)}
              >
                <Icon name="trash" size={15} />
              </button>
            </div>
          </div>
        {/each}
      </div>
    {/if}

    {#if formOpen}
      <form class="launcher-form" onsubmit={saveForm}>
        <h4>{editingId ? $t("dialog.launcherEdit") : $t("dialog.launcherAdd")}</h4>
        <div class="form-field">
          <label class="field-label" for="launcher-name">{$t("dialog.launcherName")}</label>
          <input
            id="launcher-name"
            bind:this={nameInput}
            class="text-input"
            type="text"
            bind:value={formName}
            placeholder={$t("dialog.launcherNamePlaceholder")}
            spellcheck="false"
            autocomplete="off"
          />
        </div>
        <div class="form-field">
          <label class="field-label" for="launcher-program">{$t("dialog.launcherProgram")}</label>
          <div class="program-row">
            <input
              id="launcher-program"
              class="text-input"
              type="text"
              bind:value={formProgram}
              placeholder={$t("dialog.launcherProgramPlaceholder")}
              spellcheck="false"
              autocomplete="off"
            />
            <button type="button" class="btn small" onclick={() => void pickProgram("file")}>
              {$t("dialog.launcherPickProgram")}
            </button>
            {#if isMac}
              <button type="button" class="btn small" onclick={() => void pickProgram("directory")}>
                {$t("dialog.launcherPickApp")}
              </button>
            {/if}
          </div>
        </div>
        <div class="form-field">
          <label class="field-label" for="launcher-args">{$t("dialog.launcherArgs")}</label>
          <input
            id="launcher-args"
            class="text-input mono"
            type="text"
            bind:value={formArgs}
            placeholder={$t("dialog.launcherArgsPlaceholder")}
            spellcheck="false"
            autocomplete="off"
          />
          <p class="hint">{$t("dialog.launcherArgsHint")}</p>
        </div>
        <div class="dialog-actions">
          <button type="button" class="btn small" onclick={cancelForm}>
            {$t("common.cancel")}
          </button>
          <button
            type="submit"
            class="btn small primary"
            disabled={saving || !formName.trim() || !formProgram.trim()}
          >
            {$t("common.save")}
          </button>
        </div>
      </form>
    {/if}
  </section>

  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .group {
    margin-bottom: 16px;
  }

  .group h3,
  .group-head h3 {
    margin: 0 0 8px;
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .group-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }

  .group-head h3 {
    margin: 0;
  }

  .launcher-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .launcher-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-panel);
  }

  .custom-row:hover {
    background: var(--bg-elevated);
  }

  .launcher-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    border-radius: 8px;
    background: var(--bg-elevated);
    color: var(--text-muted);
    flex: none;
  }

  .launcher-main {
    flex: 1;
    min-width: 0;
  }

  .launcher-title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .launcher-title .name {
    font-weight: 600;
    font-size: 13px;
  }

  .program {
    margin-top: 3px;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex: none;
  }

  .icon-btn.small {
    width: 26px;
    height: 26px;
  }
  .icon-btn.danger:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .btn.small {
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
  }

  .inline-confirm {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 6px;
    font-size: 12px;
    color: var(--danger);
  }

  .launcher-form {
    margin-top: 12px;
    padding: 12px 14px 4px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-elevated);
  }

  .launcher-form h4 {
    margin: 0 0 10px;
    font-size: 13px;
    font-weight: 650;
  }

  .program-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .program-row .text-input {
    flex: 1;
    min-width: 0;
  }

  .text-input.mono {
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .hint.empty {
    margin: 0;
    padding: 8px 0;
  }

  .launcher-form .dialog-actions {
    margin-top: 8px;
  }
</style>
