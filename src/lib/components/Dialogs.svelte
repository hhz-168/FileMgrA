<script lang="ts">
  import { app } from "$lib/state/app.svelte";
  import ConfirmDialog from "./dialogs/ConfirmDialog.svelte";
  import CompareDialog from "./dialogs/CompareDialog.svelte";
  import ConflictDialog from "./dialogs/ConflictDialog.svelte";
  import FileUsersDialog from "./dialogs/FileUsersDialog.svelte";
  import LaunchersDialog from "./dialogs/LaunchersDialog.svelte";
  import NetworkDialog from "./dialogs/NetworkDialog.svelte";
  import PermissionsDialog from "./dialogs/PermissionsDialog.svelte";
  import PhoneShareDialog from "./dialogs/PhoneShareDialog.svelte";
  import PreviewDialog from "./dialogs/PreviewDialog.svelte";
  import PromptDialog from "./dialogs/PromptDialog.svelte";
  import PropertiesDialog from "./dialogs/PropertiesDialog.svelte";
  import SettingsDialog from "./dialogs/SettingsDialog.svelte";
  import SftpLoginDialog from "./dialogs/SftpLoginDialog.svelte";
  import ShortcutsDialog from "./dialogs/ShortcutsDialog.svelte";
  import SnapshotsDialog from "./dialogs/SnapshotsDialog.svelte";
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
    />
  {:else if app.dialog.type === "sftpLogin"}
    <SftpLoginDialog
      title={app.dialog.title}
      username={app.dialog.username}
      authMethod={app.dialog.authMethod}
      keyPath={app.dialog.keyPath}
      rememberPassword={app.dialog.rememberPassword}
      confirmLabel={app.dialog.confirmLabel}
    />
  {:else if app.dialog.type === "conflict"}
    <ConflictDialog
      conflicts={app.dialog.conflicts}
      sources={app.dialog.sources}
      destDir={app.dialog.destDir}
      kind={app.dialog.kind}
    />
  {:else if app.dialog.type === "fileUsers"}
    <FileUsersDialog paths={app.dialog.paths} />
  {:else if app.dialog.type === "phoneShare"}
    <PhoneShareDialog path={app.dialog.path} />
  {:else if app.dialog.type === "properties"}
    <PropertiesDialog paths={app.dialog.paths} />
  {:else if app.dialog.type === "permissions"}
    <PermissionsDialog paths={app.dialog.paths} />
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
  {:else if app.dialog.type === "snapshots"}
    <SnapshotsDialog />
  {/if}
{/if}
