<script lang="ts">
  import { app } from "$lib/state/app.svelte";
  import ConfirmDialog from "./dialogs/ConfirmDialog.svelte";
  import CompareDialog from "./dialogs/CompareDialog.svelte";
  import ConflictDialog from "./dialogs/ConflictDialog.svelte";
  import LaunchersDialog from "./dialogs/LaunchersDialog.svelte";
  import NetworkDialog from "./dialogs/NetworkDialog.svelte";
  import PreviewDialog from "./dialogs/PreviewDialog.svelte";
  import PromptDialog from "./dialogs/PromptDialog.svelte";
  import PropertiesDialog from "./dialogs/PropertiesDialog.svelte";
  import SettingsDialog from "./dialogs/SettingsDialog.svelte";
  import ShortcutsDialog from "./dialogs/ShortcutsDialog.svelte";
</script>

{#if app.dialog}
  {#if app.dialog.type === "confirm"}
    <ConfirmDialog
      title={app.dialog.title}
      message={app.dialog.message}
      confirmLabel={app.dialog.confirmLabel}
      danger={app.dialog.danger}
    />
  {:else if app.dialog.type === "prompt"}
    <PromptDialog
      title={app.dialog.title}
      initial={app.dialog.initial}
      placeholder={app.dialog.placeholder}
      confirmLabel={app.dialog.confirmLabel}
      password={app.dialog.password}
      allowEmpty={app.dialog.allowEmpty}
      showUsername={app.dialog.showUsername}
      usernameInitial={app.dialog.usernameInitial}
      usernameLabel={app.dialog.usernameLabel}
      usernamePlaceholder={app.dialog.usernamePlaceholder}
    />
  {:else if app.dialog.type === "conflict"}
    <ConflictDialog
      conflicts={app.dialog.conflicts}
      sources={app.dialog.sources}
      destDir={app.dialog.destDir}
      kind={app.dialog.kind}
    />
  {:else if app.dialog.type === "properties"}
    <PropertiesDialog path={app.dialog.path} />
  {:else if app.dialog.type === "launchers"}
    <LaunchersDialog />
  {:else if app.dialog.type === "network"}
    <NetworkDialog editing={app.dialog.editing} />
  {:else if app.dialog.type === "preview"}
    <PreviewDialog path={app.dialog.path} name={app.dialog.name} />
  {:else if app.dialog.type === "compare"}
    <CompareDialog pathA={app.dialog.pathA} pathB={app.dialog.pathB} />
  {:else if app.dialog.type === "shortcuts"}
    <ShortcutsDialog />
  {:else if app.dialog.type === "settings"}
    <SettingsDialog />
  {/if}
{/if}
