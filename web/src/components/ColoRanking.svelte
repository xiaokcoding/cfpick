<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { latencyColor, latencyScale } from '../lib/format';
  import Icon from './Icon.svelte';

  const rows = $derived(store.coloRows());
  const scale = $derived(latencyScale(rows.map((c) => c.best_ms)));
  const maxCount = $derived(Math.max(1, ...(store.state?.result?.colos ?? []).map((c) => c.count)));
  const selected = $derived(store.state?.config.regions ?? []);

  function city(code: string): string {
    return store.mapData?.locations?.[code]?.[2] ?? '';
  }
</script>

<div class="colo-panel">
  <div class="card-head">
    <h2 class="serif">机房排行</h2>
    <span>{store.state?.result?.colos.length ?? 0} 个</span>
  </div>
  <div class="colo-tools">
    <div class="field-search">
      <Icon name="search" size={14} />
      <input
        type="search"
        value={store.coloQuery}
        placeholder="搜索机房"
        aria-label="搜索机房、城市或地区"
        oninput={(e) => store.setColoQuery(e.currentTarget.value)}
      />
    </div>
    <select
      class="input select colo-sort"
      aria-label="机房排序"
      value={store.coloSort}
      onchange={(e) => (store.coloSort = e.currentTarget.value as 'count' | 'latency')}
    >
      <option value="count">IP 多到少</option>
      <option value="latency">延迟低到高</option>
    </select>
  </div>
  <div class="colo-ranking">
    {#if rows.length}
      {#each rows as c, i (c.colo)}
        <button
          type="button"
          class="ranking-row"
          aria-pressed={selected.includes(c.colo)}
          onclick={() => store.queueToggleRegion(c.colo)}
        >
          <span class="ranking-num">{i + 1}</span>
          <span class="ranking-name"
            ><b>{c.colo}</b><small>{city(c.colo) || c.cc}</small></span
          >
          <span class="ranking-bar"
            ><i style="width:{Math.round((c.count / maxCount) * 100)}%"></i></span
          >
          <span class="ranking-ms c-{latencyColor(scale, c.best_ms)}">{c.best_ms.toFixed(0)} ms</span>
        </button>
      {/each}
    {:else}
      <p class="colo-empty">没有匹配的机房</p>
    {/if}
  </div>
  <p class="card-note">点击机房或地图标记，指定下次测试的地区。</p>
</div>
