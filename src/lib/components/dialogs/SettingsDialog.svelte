<script lang="ts">
  import { t } from "svelte-i18n";
  import { SUPPORTED_LOCALES } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import Modal from "../Modal.svelte";

  let changing = $state(false);

  async function onLocaleChange(event: Event) {
    const value = (event.currentTarget as HTMLSelectElement).value;
    changing = true;
    await app.changeLocale(value);
    changing = false;
  }
</script>

<Modal title={$t("dialog.settingsTitle")} onClose={() => app.closeDialog()} width="500px">
  <section class="section">
    <h3>{$t("dialog.settingsLanguage")}</h3>
    <div class="form-field">
      <select class="text-input" value={app.locale} disabled={changing} onchange={onLocaleChange}>
        {#each SUPPORTED_LOCALES as item (item.id)}
          <option value={item.id}>{item.label}</option>
        {/each}
      </select>
      <p class="hint">{$t("dialog.settingsLanguageHint")}</p>
    </div>
  </section>

  <section class="section">
    <h3>{$t("dialog.settingsPreview")}</h3>
    <label class="check-row">
      <input
        type="checkbox"
        checked={app.autoPreview}
        onchange={(event) => app.setAutoPreview((event.currentTarget as HTMLInputElement).checked)}
      />
      <span>{$t("dialog.settingsAutoPreview")}</span>
    </label>
    <p class="hint">{$t("dialog.settingsAutoPreviewHint")}</p>
  </section>

  <section class="section">
    <h3>{$t("dialog.settingsAbout")}</h3>
    <dl class="info-grid">
      <dt>{$t("app.name")}</dt>
      <dd>{$t("app.tagline")}</dd>
      <dt>{$t("dialog.settingsVersion")}</dt>
      <dd>0.1.0</dd>
    </dl>
    <p class="hint">{$t("dialog.settingsSaveLocation")}</p>
  </section>

  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .section {
    margin-bottom: 16px;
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

  .section h3 {
    margin: 0 0 8px;
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-faint);
  }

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
</style>
