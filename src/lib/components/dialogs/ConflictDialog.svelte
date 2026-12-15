<script lang="ts">
  import { t } from "svelte-i18n";
  import { app } from "$lib/state/app.svelte";
  import type { ConflictInfo } from "$lib/types";
  import Icon from "../Icon.svelte";
  import Modal from "../Modal.svelte";

  let {
    conflicts,
    kind,
  }: {
    conflicts: ConflictInfo[];
    sources: string[];
    destDir: string;
    kind: "copy" | "move";
  } = $props();

  const names = $derived(
    conflicts
      .slice(0, 6)
      .map((item) => item.name)
      .join("、") + (conflicts.length > 6 ? "…" : "")
  );
</script>

<Modal title={$t("dialog.conflictTitle")} onClose={() => app.resolveConflict(null)} width="500px">
  <div class="dialog-lead">
    <span class="dialog-icon">
      <Icon name="alert" size={19} />
    </span>
    <div>
      <p class="dialog-message">
        {$t("dialog.conflictMessage", {
          values: { count: conflicts.length, names },
        })}
      </p>
      <p class="hint">{$t(kind === "copy" ? "op.copying" : "op.moving")}</p>
    </div>
  </div>
  <div class="dialog-actions">
    <button type="button" class="btn" onclick={() => app.resolveConflict(null)}>
      {$t("dialog.conflictCancel")}
    </button>
    <button type="button" class="btn" onclick={() => app.resolveConflict("skip")}>
      {$t("dialog.conflictSkip")}
    </button>
    <button type="button" class="btn danger" onclick={() => app.resolveConflict("overwrite")}>
      {$t("dialog.conflictOverwrite")}
    </button>
    <button type="button" class="btn primary" onclick={() => app.resolveConflict("rename")}>
      {$t("dialog.conflictRename")}
    </button>
  </div>
</Modal>
