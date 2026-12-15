<script lang="ts">
  import { store } from '../lib/store.svelte';
</script>

{#if store.alertError || (store.state?.result?.warnings?.length ?? 0) > 0}
  <div class="alerts">
    {#if store.alertError}
      <div class="err" role="alert">{store.alertError}</div>
    {/if}
    {#each store.state?.result?.warnings ?? [] as warning}
      <div class="warn">⚠ {warning}</div>
    {/each}
  </div>
{/if}
