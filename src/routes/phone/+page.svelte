<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { t } from "svelte-i18n";
  import Pane from "$lib/components/Pane.svelte";
  import ToastStack from "$lib/components/ToastStack.svelte";
  import { app } from "$lib/state/app.svelte";

  onMount(() => {
    void app.init();
  });

  onDestroy(() => {
    app.dispose();
  });
</script>

{#if app.ready && app.panes[0]}
  <div class="phone-shell">
    <Pane pane={app.panes[0]} index={0} isActive={true} />
    <ToastStack />
  </div>
{:else}
  <div class="splash">
    <span class="splash-logo">
      <img src="brand-icon.png" alt="" width="64" height="64" draggable="false" />
    </span>
    <div class="splash-text">
      <strong>FileMgrA</strong>
      <span class="splash-sub">{$t("app.tagline")}</span>
    </div>
    <span class="spinner"></span>
  </div>
{/if}

<style>
  .phone-shell {
    display: flex;
    flex-direction: column;
    height: 100dvh;
    width: 100vw;
    overflow: hidden;
    padding: 6px;
    box-sizing: border-box;
    background: var(--bg);
  }
  .phone-shell :global(.pane) {
    flex: 1;
    min-height: 0;
  }
  .phone-shell :global(.pane-toolbar) {
    flex-wrap: wrap;
    height: auto;
    min-height: 44px;
    row-gap: 4px;
    padding-top: 4px;
    padding-bottom: 4px;
  }
  .phone-shell :global(.icon-btn) {
    width: 40px;
    height: 40px;
  }
  .phone-shell :global(.filter-wrap) {
    flex: 1 1 140px;
    min-width: 120px;
  }
  .splash {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    height: 100dvh;
    background: var(--bg);
    color: var(--text);
  }
  .splash-logo {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 64px;
    height: 64px;
    border-radius: 18px;
    overflow: hidden;
    box-shadow: 0 10px 28px rgba(47, 111, 236, 0.35);
  }
  .splash-logo img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .splash-text {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
  }
  .splash-text strong {
    font-size: 20px;
    letter-spacing: -0.02em;
  }
  .splash-sub {
    color: var(--text-muted);
    font-size: 12.5px;
  }
</style>
