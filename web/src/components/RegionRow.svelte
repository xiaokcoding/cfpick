<script lang="ts">
  import { store } from '../lib/store.svelte';
  const regions = $derived(store.state?.config.regions ?? []);
</script>

<div class="region-row">
  {#if regions.length}
    <span>已指定</span>
    {#each regions as code}
      <button
        type="button"
        class="btn sm region-chip"
        aria-label={`移除 ${code}`}
        onclick={() => store.queueToggleRegion(code)}>{code} ×</button
      >
    {/each}
  {:else}
    <span>当前不限地区</span>
  {/if}
</div>
