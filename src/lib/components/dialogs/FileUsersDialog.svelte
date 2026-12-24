<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "svelte-i18n";
  import { api, toAppError } from "$lib/api";
  import { translateError } from "$lib/i18n";
  import { app } from "$lib/state/app.svelte";
  import type { AppError, FileUserProcess, FileUsersResult } from "$lib/types";
  import { isWindowsOs } from "$lib/utils";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  let { paths }: { paths: string[] } = $props();

  let result = $state<FileUsersResult | null>(null);
  let error = $state<AppError | null>(null);
  let loading = $state(true);
  let confirmPid = $state<number | null>(null);
  let terminatingPid = $state<number | null>(null);
  let requestSeq = 0;

  const isWindows = $derived(
    result ? result.platform === "windows" : isWindowsOs()
  );
  const title = $derived(
    $t(isWindows ? "dialog.fileUsersTitleWindows" : "dialog.fileUsersTitleUnix")
  );

  async function load() {
    const seq = ++requestSeq;
    loading = true;
    error = null;
    confirmPid = null;
    try {
      const data = await api.findFileUsers(paths);
      if (seq !== requestSeq) return;
      result = data;
    } catch (err) {
      if (seq !== requestSeq) return;
      error = toAppError(err);
      result = null;
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  onMount(() => {
    void load();
    return () => {
      requestSeq += 1;
    };
  });

  async function terminate(process: FileUserProcess) {
    if (terminatingPid !== null) return;
    terminatingPid = process.pid;
    try {
      const outcome = await api.terminateFileUser(
        process.pid,
        paths,
        process.name,
        process.executablePath,
        process.startToken
      );
      const key =
        outcome.status === "terminated"
          ? "toast.fileUsersTerminated"
          : outcome.status === "signalSent"
            ? "toast.fileUsersSignalSent"
            : outcome.status === "alreadyExited"
              ? "toast.fileUsersAlreadyExited"
              : "toast.fileUsersStillRunning";
      app.toast(
        outcome.status === "stillRunning" ? "info" : "success",
        $t(key, { values: { name: process.name } })
      );
      confirmPid = null;
      if (outcome.status === "signalSent" || outcome.status === "stillRunning") {
        await new Promise((resolve) => setTimeout(resolve, 700));
      }
      await load();
    } catch (err) {
      app.errorToast(err);
      confirmPid = null;
      await load();
    } finally {
      terminatingPid = null;
    }
  }

  function warningLabel(code: string): string | null {
    const keys: Record<string, string> = {
      inputTruncated: "dialog.fileUsersWarnInputTruncated",
      folderTruncated: "dialog.fileUsersWarnFolderTruncated",
      directoryScanTruncated: "dialog.fileUsersWarnDirectoryScanTruncated",
      mappingTruncated: "dialog.fileUsersWarnMappingTruncated",
      resultTruncated: "dialog.fileUsersWarnResultTruncated",
      mayOmitOtherUsers: "dialog.fileUsersWarnMayOmitOtherUsers",
      permissionLimited: "dialog.fileUsersWarnPermissionLimited",
      accessModeUnavailable: "dialog.fileUsersWarnAccessModeUnavailable",
      targetInaccessible: "dialog.fileUsersWarnTargetInaccessible",
      restartManagerFailed: "dialog.fileUsersWarnRestartManagerFailed",
    };
    const key = keys[code];
    return key ? $t(key) : null;
  }

  function accessLabel(mode: string | null): string {
    switch (mode) {
      case "read":
        return $t("dialog.fileUsersAccessRead");
      case "write":
        return $t("dialog.fileUsersAccessWrite");
      case "readWrite":
        return $t("dialog.fileUsersAccessReadWrite");
      case "append":
        return $t("dialog.fileUsersAccessAppend");
      default:
        return $t("dialog.fileUsersAccessUnknown");
    }
  }

  function kindLabel(kind: string): string {
    switch (kind) {
      case "directory":
        return $t("dialog.fileUsersKindDirectory");
      case "cwd":
        return $t("dialog.fileUsersKindCwd");
      case "executable":
        return $t("dialog.fileUsersKindExecutable");
      case "mappedFile":
        return $t("dialog.fileUsersKindMappedFile");
      case "reported":
        return $t("dialog.fileUsersKindReported");
      default:
        return $t("dialog.fileUsersKindOpenFile");
    }
  }

  function blockedLabel(reason: string | null): string {
    switch (reason) {
      case "self":
        return $t("dialog.fileUsersBlockedSelf");
      case "criticalProcess":
        return $t("dialog.fileUsersBlockedCritical");
      default:
        return $t("dialog.fileUsersBlockedSystem");
    }
  }
</script>

<Modal {title} onClose={() => app.closeDialog()} width="880px" resizable>
  <div class="target-box">
    <div class="target-head">
      <span class="target-label">
        {$t("dialog.fileUsersTargets", { values: { count: paths.length } })}
      </span>
      {#if result && !loading}
        <span class="summary">
          {$t("dialog.fileUsersSummary", {
            values: {
              processes: result.processes.length,
              checked: result.checkedPathCount,
            },
          })}
        </span>
      {/if}
      <button
        type="button"
        class="btn ghost refresh-btn"
        disabled={loading || terminatingPid !== null}
        onclick={() => void load()}
      >
        <Icon name="refresh" size={14} />
        {$t("dialog.fileUsersRefresh")}
      </button>
    </div>
    <div class="target-list">
      {#each paths as path, index (index)}
        <div class="target-path" title={path}>{path}</div>
      {/each}
    </div>
  </div>

  {#if result}
    {#each result.warnings as code (code)}
      {#if warningLabel(code)}
        <div class="notice">
          <Icon name="alert" size={15} />
          <span>{warningLabel(code)}</span>
        </div>
      {/if}
    {/each}
    {#if result.inaccessibleProcessCount > 0}
      <div class="notice">
        <Icon name="alert" size={15} />
        <span>
          {$t("dialog.fileUsersInaccessibleProcesses", {
            values: { count: result.inaccessibleProcessCount },
          })}
        </span>
      </div>
    {/if}
  {/if}

  {#if loading}
    <div class="state">
      <span class="spinner"></span>
      <span>{$t("dialog.fileUsersScanning")}</span>
    </div>
  {:else if error}
    <div class="state error">
      <Icon name="alert" size={20} />
      <span>{$t("dialog.fileUsersLoadFailed")}：{translateError(error, $t)}</span>
      <button type="button" class="btn" onclick={() => void load()}>
        {$t("dialog.fileUsersRetry")}
      </button>
    </div>
  {:else if result && result.processes.length === 0}
    <div class="state empty">
      <span class="empty-icon"><Icon name="check" size={20} /></span>
      <strong>{$t("dialog.fileUsersEmpty")}</strong>
      <span class="empty-hint">{$t("dialog.fileUsersEmptyHint")}</span>
    </div>
  {:else if result}
    <div class="process-list">
      {#each result.processes as process (process.pid)}
        <section class="process-card">
          <div class="process-head">
            <span class="process-icon"><Icon name="activity" size={17} /></span>
            <div class="process-title">
              <span class="process-name" title={process.name}>{process.name}</span>
              <span class="badge">
                {$t("dialog.fileUsersPid", { values: { pid: process.pid } })}
              </span>
              <span class="process-user">
                <Icon name="user" size={13} />
                {process.user ?? $t("dialog.fileUsersUnknownUser")}
              </span>
            </div>
            <button
              type="button"
              class="btn danger end-btn"
              disabled={!process.canTerminate || terminatingPid !== null}
              title={process.canTerminate
                ? $t("dialog.fileUsersEndProcess")
                : blockedLabel(process.terminateBlockedReason)}
              onclick={() => (confirmPid = process.pid)}
            >
              <Icon name="stop" size={13} />
              {$t("dialog.fileUsersEndProcess")}
            </button>
          </div>
          <div
            class="executable-path"
            title={process.executablePath ?? $t("dialog.fileUsersUnknownExecutable")}
          >
            {process.executablePath ?? $t("dialog.fileUsersUnknownExecutable")}
          </div>
          {#if !process.canTerminate}
            <div class="blocked-reason">
              <Icon name="shield" size={13} />
              {blockedLabel(process.terminateBlockedReason)}
            </div>
          {/if}
          <div class="hit-list">
            {#each process.hits as hit, index (index)}
              <div class="hit-row">
                <span class="hit-path" title={hit.path ?? $t("dialog.fileUsersHitUnknownPath")}>
                  {hit.path ?? $t("dialog.fileUsersHitUnknownPath")}
                </span>
                <span class="hit-badges">
                  <span class="badge accent">{kindLabel(hit.kind)}</span>
                  <span class="badge">{accessLabel(hit.accessMode)}</span>
                  {#if hit.deleted}
                    <span class="badge danger">{$t("dialog.fileUsersDeleted")}</span>
                  {/if}
                </span>
              </div>
            {/each}
          </div>
          {#if confirmPid === process.pid}
            <div class="confirm-panel">
              <div class="confirm-message">
                <Icon name="alert" size={16} />
                <span>
                  {$t(
                    isWindows
                      ? "dialog.fileUsersConfirmEndWindows"
                      : "dialog.fileUsersConfirmEndUnix",
                    { values: { name: process.name, pid: process.pid } }
                  )}
                </span>
              </div>
              <div class="confirm-actions">
                <button
                  type="button"
                  class="btn"
                  disabled={terminatingPid !== null}
                  onclick={() => (confirmPid = null)}
                >
                  {$t("common.cancel")}
                </button>
                <button
                  type="button"
                  class="btn danger"
                  disabled={terminatingPid !== null}
                  onclick={() => void terminate(process)}
                >
                  {#if terminatingPid === process.pid}
                    <span class="spinner"></span>
                    {$t("dialog.fileUsersTerminating")}
                  {:else}
                    {$t(
                      isWindows
                        ? "dialog.fileUsersConfirmEndButtonWindows"
                        : "dialog.fileUsersConfirmEndButtonUnix"
                    )}
                  {/if}
                </button>
              </div>
            </div>
          {/if}
        </section>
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
  .target-box {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-elevated);
    padding: 10px 12px;
    margin-bottom: 12px;
  }

  .target-head {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    margin-bottom: 6px;
  }

  .target-label {
    font-size: 12px;
    font-weight: 700;
    color: var(--text-muted);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .summary {
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .refresh-btn {
    margin-left: auto;
    height: 28px;
  }

  .target-list {
    max-height: 76px;
    overflow-y: auto;
  }

  .target-path {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    line-height: 1.55;
    user-select: text;
  }

  .notice {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 10px;
    margin-bottom: 8px;
    border: 1px solid var(--warning-soft);
    border-radius: var(--radius-sm);
    background: var(--warning-soft);
    color: var(--text);
    font-size: 12.5px;
    line-height: 1.5;
  }

  .notice :global(.icon) {
    color: var(--warning);
    margin-top: 1px;
  }

  .state {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    min-height: 180px;
    color: var(--text-muted);
    font-size: 13.5px;
    text-align: center;
    padding: 20px;
  }

  .state.error {
    color: var(--danger);
  }

  .empty-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: var(--success-soft);
    color: var(--success);
  }

  .empty strong {
    color: var(--text);
    font-size: 14.5px;
  }

  .empty-hint {
    max-width: 520px;
    line-height: 1.6;
    font-size: 12.5px;
  }

  .process-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-height: 52vh;
    overflow-y: auto;
    padding-right: 2px;
  }

  .process-card {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-panel);
    padding: 12px;
    box-shadow: var(--shadow-sm);
  }

  .process-head {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .process-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 9px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .process-title {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
    flex: 1;
  }

  .process-name {
    font-size: 14px;
    font-weight: 650;
    color: var(--text);
    max-width: 340px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .process-user {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .end-btn {
    flex: none;
    height: 30px;
  }

  .executable-path {
    margin: 8px 0 0 44px;
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--text-faint);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    user-select: text;
  }

  .blocked-reason {
    display: flex;
    align-items: center;
    gap: 5px;
    margin: 6px 0 0 44px;
    font-size: 12px;
    color: var(--warning);
  }

  .hit-list {
    margin: 10px 0 0 44px;
    border-top: 1px solid var(--border);
  }

  .hit-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 0;
    border-bottom: 1px solid var(--border);
  }

  .hit-row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
  }

  .hit-path {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    user-select: text;
  }

  .hit-badges {
    display: inline-flex;
    gap: 5px;
    flex-wrap: wrap;
    justify-content: flex-end;
    flex: none;
  }

  .confirm-panel {
    margin: 12px 0 0 44px;
    padding: 11px 12px;
    border: 1px solid var(--danger-soft);
    border-radius: var(--radius-sm);
    background: var(--danger-soft);
  }

  .confirm-message {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    font-size: 13px;
    line-height: 1.6;
    color: var(--text);
  }

  .confirm-message :global(.icon) {
    color: var(--danger);
    margin-top: 2px;
    flex: none;
  }

  .confirm-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 10px;
    flex-wrap: wrap;
  }

  @media (max-width: 640px) {
    .executable-path,
    .blocked-reason,
    .hit-list,
    .confirm-panel {
      margin-left: 0;
    }

    .hit-row {
      align-items: flex-start;
      flex-direction: column;
      gap: 5px;
    }

    .hit-badges {
      justify-content: flex-start;
    }
  }
</style>
