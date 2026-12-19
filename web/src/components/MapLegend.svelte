<script lang="ts">
  import { LATENCY_TIERS } from '../lib/format';

  let { showTiers }: { showTiers: boolean } = $props();
</script>

<div class="map-legend">
  {#if showTiers}
    <b>地区最低延迟</b>
    {#each LATENCY_TIERS as item}
      <span class="legend-item c-{item.color}"><i></i>{item.label}</span>
    {/each}
  {/if}
  <span class="legend-size">圆点越大，可用 IP 越多</span>
</div>
