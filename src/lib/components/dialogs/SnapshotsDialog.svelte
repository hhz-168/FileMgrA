<script lang="ts">
  import { t } from "svelte-i18n";
  import { app, MAX_SNAPSHOT_NAME_LENGTH } from "$lib/state/app.svelte";
  import type { WorkspaceSnapshot } from "$lib/types";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  type ConfirmKind = "restore" | "update" | "delete";

  let newName = $state("");
  let confirming = $state<{ id: string; kind: ConfirmKind } | null>(null);
  let overwriteConfirmId = $state<string | null>(null);
  let editingId = $state<string | null>(null);
  let editingName = $state("");
  let editInput = $state<HTMLInputElement | null>(null);

  const sorted = $derived(
    [...app.snapshots].sort((a, b) => b.updatedAt - a.updatedAt)
  );

  $effect(() => {
    if (editingId && editInput) {
      editInput.focus();
      editInput.select();
    }
  });

  function createSnapshot(event: SubmitEvent) {
    event.preventDefault();
    const name = newName.trim();
    if (!name) return;
    const existing = app.findSnapshotByName(name);
    if (existing && overwriteConfirmId !== existing.id) {
      // 同名先警告，再按一次才覆蓋，避免誤蓋掉舊快照
      overwriteConfirmId = existing.id;
      return;
    }
    const ok = existing
      ? app.overwriteSnapshot(existing.id, name)
      : app.createSnapshot(name) !== null;
    if (ok) {
      newName = "";
      overwriteConfirmId = null;
      confirming = null;
    }
  }

  function runAction(snapshot: WorkspaceSnapshot, kind: ConfirmKind) {
    if (confirming?.id !== snapshot.id || confirming.kind !== kind) {
      confirming = { id: snapshot.id, kind };
      return;
    }
    confirming = null;
    if (kind === "restore") {
      void app.restoreSnapshot(snapshot.id);
    } else if (kind === "update") {
      app.overwriteSnapshot(snapshot.id);
    } else {
      app.deleteSnapshot(snapshot.id);
    }
  }

  function startRename(snapshot: WorkspaceSnapshot) {
    editingId = snapshot.id;
    editingName = snapshot.name;
    confirming = null;
  }

  function saveRename(snapshot: WorkspaceSnapshot) {
    if (app.renameSnapshot(snapshot.id, editingName)) {
      editingId = null;
    }
  }

  function tabCount(snapshot: WorkspaceSnapshot): number {
    return snapshot.panes.reduce((sum, pane) => sum + pane.tabs.length, 0);
  }

  function activePaths(snapshot: WorkspaceSnapshot): string {
    const visibleCount =
      snapshot.layout === "1"
        ? 1
        : snapshot.layout === "2v" || snapshot.layout === "2h"
          ? 2
          : snapshot.layout === "3v"
            ? 3
            : 4;
    return snapshot.panes
      .slice(0, visibleCount)
      .map((pane) => pane.tabs[pane.activeIndex]?.path ?? "")
      .filter(Boolean)
      .join(" · ");
  }

  function formatDate(timestamp: number): string {
    return new Intl.DateTimeFormat(app.locale, {
      dateStyle: "medium",
      timeStyle: "short",
    }).format(new Date(timestamp));
  }
</script>

<Modal title={$t("dialog.snapshotsTitle")} onClose={() => app.closeDialog()} width="660px">
  <p class="hint intro">{$t("dialog.snapshotHint")}</p>

  <form class="create-row" onsubmit={createSnapshot}>
    <input
      class="text-input"
      type="text"
      bind:value={newName}
      maxlength={MAX_SNAPSHOT_NAME_LENGTH}
      placeholder={$t("dialog.snapshotNamePlaceholder")}
      autocomplete="off"
      oninput={() => (overwriteConfirmId = null)}
    />
    <button type="submit" class="btn primary" disabled={!newName.trim()}>
      <Icon name="camera" size={15} />
      {overwriteConfirmId
        ? $t("dialog.snapshotOverwriteConfirm")
        : $t("dialog.snapshotCreate")}
    </button>
  </form>
  {#if overwriteConfirmId}
    <p class="hint warn">
      {$t("dialog.snapshotNameTakenHint", { values: { name: newName.trim() } })}
    </p>
  {/if}

  {#if sorted.length === 0}
    <p class="hint empty">{$t("dialog.snapshotEmpty")}</p>
  {:else}
    <div class="snapshot-list">
      {#each sorted as snapshot (snapshot.id)}
        <div class="snapshot-row">
          <span class="snapshot-icon">
            <Icon name="camera" size={17} />
          </span>
          <div class="snapshot-main">
            {#if editingId === snapshot.id}
              <div class="rename-row">
                <input
                  class="text-input"
                  type="text"
                  bind:this={editInput}
                  bind:value={editingName}
                  maxlength={MAX_SNAPSHOT_NAME_LENGTH}
                  autocomplete="off"
                  onkeydown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      saveRename(snapshot);
                    } else if (event.key === "Escape") {
                      event.stopPropagation();
                      editingId = null;
                    }
                  }}
                />
                <button
                  type="button"
                  class="icon-btn small"
                  title={$t("common.save")}
                  aria-label={$t("common.save")}
                  disabled={!editingName.trim()}
                  onclick={() => saveRename(snapshot)}
                >
                  <Icon name="check" size={15} />
                </button>
                <button
                  type="button"
                  class="icon-btn small"
                  title={$t("common.cancel")}
                  aria-label={$t("common.cancel")}
                  onclick={() => (editingId = null)}
                >
                  <Icon name="x" size={15} />
                </button>
              </div>
            {:else}
              <div class="snapshot-title">
                <span class="name" title={snapshot.name}>
                  {snapshot.name}
                </span>
                <span class="badge">
                  {$t("dialog.snapshotSummary", {
                    values: {
                      layout: $t(`toolbar.layout.${snapshot.layout}`),
                      count: tabCount(snapshot),
                    },
                  })}
                </span>
              </div>
            {/if}
            <div class="paths" title={activePaths(snapshot)}>
              {activePaths(snapshot)}
            </div>
            <div class="date">
              {snapshot.updatedAt > snapshot.createdAt
                ? $t("dialog.snapshotUpdatedAt", {
                    values: { date: formatDate(snapshot.updatedAt) },
                  })
                : $t("dialog.snapshotCreatedAt", {
                    values: { date: formatDate(snapshot.createdAt) },
                  })}
            </div>
          </div>
          <div class="row-actions">
            <button
              type="button"
              class="btn small primary"
              onclick={() => runAction(snapshot, "restore")}
            >
              {confirming?.id === snapshot.id && confirming.kind === "restore"
                ? $t("dialog.snapshotRestoreConfirm")
                : $t("dialog.snapshotRestore")}
            </button>
            <button
              type="button"
              class="btn small"
              class:danger={confirming?.id === snapshot.id &&
                confirming.kind === "update"}
              onclick={() => runAction(snapshot, "update")}
            >
              {confirming?.id === snapshot.id && confirming.kind === "update"
                ? $t("dialog.snapshotUpdateConfirm")
                : $t("dialog.snapshotUpdate")}
            </button>
            <button
              type="button"
              class="icon-btn small"
              title={$t("dialog.snapshotRename")}
              aria-label={$t("dialog.snapshotRename")}
              onclick={() => startRename(snapshot)}
            >
              <Icon name="edit" size={15} />
            </button>
            {#if confirming?.id === snapshot.id && confirming.kind === "delete"}
              <button
                type="button"
                class="btn small danger"
                onclick={() => runAction(snapshot, "delete")}
              >
                {$t("dialog.snapshotDeleteConfirm")}
              </button>
            {:else}
              <button
                type="button"
                class="icon-btn small danger"
                title={$t("common.delete")}
                aria-label={$t("common.delete")}
                onclick={() => runAction(snapshot, "delete")}
              >
                <Icon name="trash" size={15} />
              </button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {/if}

  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.closeDialog()}>
      {$t("common.close")}
    </button>
  </div>
</Modal>

<style>
  .hint.intro {
    margin: 0 0 12px;
  }

  .hint.warn {
    color: var(--danger);
  }

  .hint.empty {
    margin: 14px 0 0;
    padding: 8px 0;
  }

  .create-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .create-row .text-input {
    flex: 1;
    min-width: 0;
  }

  .snapshot-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 14px;
  }

  .snapshot-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-panel);
  }

  .snapshot-row:hover {
    background: var(--bg-elevated);
  }

  .snapshot-icon {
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

  .snapshot-main {
    flex: 1;
    min-width: 0;
  }

  .snapshot-title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .snapshot-title .name {
    font-weight: 600;
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 320px;
  }

  .rename-row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .rename-row .text-input {
    flex: 1;
    min-width: 0;
    height: 28px;
  }

  .paths {
    margin-top: 3px;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .date {
    margin-top: 2px;
    font-size: 11px;
    color: var(--text-faint);
  }

  .row-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .btn.small {
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
  }

  .icon-btn.small {
    width: 26px;
    height: 26px;
  }

  .icon-btn.danger:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }
</style>
