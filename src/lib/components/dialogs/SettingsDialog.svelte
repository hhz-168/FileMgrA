<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { t } from "svelte-i18n";
  import { SUPPORTED_LOCALES } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { ThemeId } from "$lib/types";
  import Modal from "../Modal.svelte";

  const themes: {
    id: ThemeId;
    labelKey: string;
    bg: string;
    panel: string;
    border: string;
    text: string;
    accent: string;
  }[] = [
    {
      id: "system",
      labelKey: "dialog.themeSystem",
      bg: "linear-gradient(135deg, #f6f7f9 0 50%, #15181e 50% 100%)",
      panel: "#ffffff",
      border: "#cfd6e2",
      text: "#1a2231",
      accent: "#2f6fec",
    },
    {
      id: "light",
      labelKey: "dialog.themeLight",
      bg: "#f6f7f9",
      panel: "#ffffff",
      border: "#dfe4eb",
      text: "#1a2231",
      accent: "#2f6fec",
    },
    {
      id: "dark",
      labelKey: "dialog.themeDark",
      bg: "#15181e",
      panel: "#1b1f27",
      border: "#2b323e",
      text: "#e7ebf2",
      accent: "#6f9dff",
    },
    {
      id: "midnight",
      labelKey: "dialog.themeMidnight",
      bg: "#0b1020",
      panel: "#111830",
      border: "#1f2b48",
      text: "#e6edff",
      accent: "#6ea8ff",
    },
    {
      id: "forest",
      labelKey: "dialog.themeForest",
      bg: "#0f1713",
      panel: "#14201a",
      border: "#24372c",
      text: "#e3f0e8",
      accent: "#5fcb8a",
    },
    {
      id: "nord",
      labelKey: "dialog.themeNord",
      bg: "#eef1f5",
      panel: "#fafbfd",
      border: "#d2dae5",
      text: "#23303f",
      accent: "#3d7ea6",
    },
    {
      id: "sepia",
      labelKey: "dialog.themeSepia",
      bg: "#f7f2e7",
      panel: "#fffdf7",
      border: "#e0d5bf",
      text: "#3b3323",
      accent: "#b0661f",
    },
    {
      id: "sakura",
      labelKey: "dialog.themeSakura",
      bg: "#fdf3f6",
      panel: "#ffffff",
      border: "#f2d7e0",
      text: "#3d2430",
      accent: "#d14d7e",
    },
    {
      id: "ocean",
      labelKey: "dialog.themeOcean",
      bg: "#06202b",
      panel: "#0a2b3a",
      border: "#14404f",
      text: "#e2f4f8",
      accent: "#2ec4d8",
    },
    {
      id: "lavender",
      labelKey: "dialog.themeLavender",
      bg: "#f4f1fb",
      panel: "#ffffff",
      border: "#e0d6f2",
      text: "#2e2445",
      accent: "#7c4dd6",
    },
    {
      id: "amoled",
      labelKey: "dialog.themeAmoled",
      bg: "#000000",
      panel: "#0a0a0c",
      border: "#1e1e24",
      text: "#f2f4f8",
      accent: "#4da3ff",
    },
    {
      id: "sunset",
      labelKey: "dialog.themeSunset",
      bg: "#1d1220",
      panel: "#281830",
      border: "#3a2544",
      text: "#fbeee6",
      accent: "#ff8a4d",
    },
  ];

  const CURRENT_VERSION = "0.2.2";
  const RELEASES_URL = "https://github.com/hhz-168/FileMgrA/releases";
  const LATEST_RELEASE_API = "https://api.github.com/repos/hhz-168/FileMgrA/releases/latest";

  type UpdateStatus =
    | { kind: "idle" }
    | { kind: "checking" }
    | { kind: "upToDate" }
    | { kind: "available"; version: string; url: string }
    | { kind: "error" };

  let changing = $state(false);
  let updateStatus = $state<UpdateStatus>({ kind: "idle" });

  async function onLocaleChange(event: Event) {
    const value = (event.currentTarget as HTMLSelectElement).value;
    changing = true;
    await app.changeLocale(value);
    changing = false;
  }

  function compareVersions(a: string, b: string): number {
    const pa = a.replace(/^v/i, "").split(".").map((n) => Number.parseInt(n, 10) || 0);
    const pb = b.replace(/^v/i, "").split(".").map((n) => Number.parseInt(n, 10) || 0);
    const len = Math.max(pa.length, pb.length);
    for (let i = 0; i < len; i++) {
      const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
      if (diff !== 0) return diff;
    }
    return 0;
  }

  function openExternal(url: string) {
    void openUrl(url).catch(() => {
      window.open(url, "_blank", "noopener,noreferrer");
    });
  }

  async function checkForUpdate() {
    updateStatus = { kind: "checking" };
    try {
      const res = await fetch(LATEST_RELEASE_API, {
        headers: { Accept: "application/vnd.github+json" },
      });
      if (!res.ok) {
        updateStatus = { kind: "error" };
        return;
      }
      const data = (await res.json()) as { tag_name?: string; html_url?: string };
      const tag = data.tag_name?.trim();
      if (!tag) {
        updateStatus = { kind: "error" };
        return;
      }
      if (compareVersions(tag, CURRENT_VERSION) > 0) {
        updateStatus = {
          kind: "available",
          version: tag,
          url: data.html_url || RELEASES_URL,
        };
      } else {
        updateStatus = { kind: "upToDate" };
      }
    } catch {
      updateStatus = { kind: "error" };
    }
  }
</script>

<Modal title={$t("dialog.settingsTitle")} onClose={() => app.closeDialog()} width="500px">
  <section class="section">
    <h3>{$t("dialog.settingsTheme")}</h3>
    <div class="theme-grid" role="radiogroup" aria-label={$t("dialog.settingsTheme")}>
      {#each themes as theme (theme.id)}
        <button
          type="button"
          class="theme-card"
          class:active={app.theme === theme.id}
          role="radio"
          aria-checked={app.theme === theme.id}
          title={$t(theme.labelKey)}
          onclick={() => app.setTheme(theme.id)}
        >
          <span class="theme-preview" style="background: {theme.bg}">
            <span class="theme-preview-panel" style="background: {theme.panel}; border-color: {theme.border}">
              <span class="theme-preview-line" style="background: {theme.text}"></span>
              <span class="theme-preview-line short" style="background: {theme.text}"></span>
              <span class="theme-preview-accent" style="background: {theme.accent}"></span>
            </span>
          </span>
          <span class="theme-name">{$t(theme.labelKey)}</span>
        </button>
      {/each}
    </div>
    <p class="hint">{$t("dialog.settingsThemeHint")}</p>
  </section>

  <section class="section">
    <h3>{$t("dialog.settingsEffects")}</h3>
    <label class="check-row">
      <input
        type="checkbox"
        checked={app.visualEffects}
        onchange={(event) => app.setVisualEffects((event.currentTarget as HTMLInputElement).checked)}
      />
      <span>{$t("dialog.settingsVisualEffects")}</span>
    </label>
    <p class="hint">{$t("dialog.settingsVisualEffectsHint")}</p>
  </section>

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
      <dd class="version-cell">
        <div class="version-row">
          <span>{CURRENT_VERSION}</span>
          <button
            type="button"
            class="link-btn"
            disabled={updateStatus.kind === "checking"}
            onclick={checkForUpdate}
          >
            {updateStatus.kind === "checking"
              ? $t("dialog.settingsCheckingUpdate")
              : $t("dialog.settingsCheckUpdate")}
          </button>
        </div>
        {#if updateStatus.kind === "upToDate"}
          <div class="update-status ok">{$t("dialog.settingsUpToDate")}</div>
        {:else if updateStatus.kind === "available"}
          <div class="update-status available">
            <span>{$t("dialog.settingsUpdateAvailable", { values: { version: updateStatus.version } })}</span>
            <button type="button" class="link-btn" onclick={() => openExternal(updateStatus.kind === "available" ? updateStatus.url : RELEASES_URL)}>
              {$t("dialog.settingsOpenReleases")} ↗
            </button>
          </div>
        {:else if updateStatus.kind === "error"}
          <div class="update-status err">
            <span>{$t("dialog.settingsCheckFailed")}</span>
            <button type="button" class="link-btn" onclick={() => openExternal(RELEASES_URL)}>
              {$t("dialog.settingsOpenReleases")} ↗
            </button>
          </div>
        {/if}
      </dd>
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

  .theme-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px;
    margin-bottom: 8px;
  }

  .theme-card {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 5px;
    padding: 5px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg-panel);
    text-align: left;
    transition:
      border-color var(--transition-fast),
      box-shadow var(--transition-fast),
      transform var(--transition-fast);
  }

  .theme-card:hover {
    border-color: var(--border-strong);
    transform: translateY(-1px);
  }

  .theme-card.active {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .theme-preview {
    display: flex;
    align-items: flex-end;
    justify-content: flex-end;
    height: 46px;
    padding: 5px;
    border-radius: 7px;
    border: 1px solid var(--border);
    overflow: hidden;
  }

  .theme-preview-panel {
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: 78%;
    height: 100%;
    padding: 5px 5px 0;
    border: 1px solid;
    border-radius: 4px 4px 0 0;
  }

  .theme-preview-line {
    height: 3px;
    width: 100%;
    border-radius: 999px;
    opacity: 0.75;
  }

  .theme-preview-line.short {
    width: 60%;
  }

  .theme-preview-accent {
    margin-top: auto;
    height: 4px;
    width: 45%;
    border-radius: 999px;
  }

  .theme-name {
    font-size: 11.5px;
    color: var(--text-muted);
    padding: 0 1px 1px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .theme-card.active .theme-name {
    color: var(--text);
    font-weight: 600;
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
  .version-cell {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .version-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .update-status {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12px;
  }

  .update-status.ok {
    color: var(--text-muted);
  }

  .update-status.available {
    color: var(--accent);
    font-weight: 500;
  }

  .update-status.err {
    color: var(--text-muted);
  }

  .link-btn {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    font-size: 12.5px;
    cursor: pointer;
    text-decoration: none;
  }

  .link-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .link-btn:hover:not(:disabled) {
    text-decoration: underline;
  }
</style>
