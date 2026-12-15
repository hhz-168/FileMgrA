<script lang="ts">
  import "../app.css";
  import { setupI18n } from "$lib/i18n";

  let { children } = $props();

  setupI18n();
</script>

{@render children()}
