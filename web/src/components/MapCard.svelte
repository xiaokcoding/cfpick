<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { latencyScale } from '../lib/format';
  import Icon from './Icon.svelte';
  import MapCanvas from './MapCanvas.svelte';
  import RegionRow from './RegionRow.svelte';
  import ColoRanking from './ColoRanking.svelte';

  const result = $derived(store.state?.result ?? null);
  const rows = $derived(store.coloRows());
  const scale = $derived(latencyScale(rows.map((c) => c.best_ms)));
  const maxCount = $derived(Math.max(1, ...(result?.colos ?? []).map((c) => c.count)));
</script>

{#if result}
  <section class="c-card map-workspace">
    <div class="map-workspace-head">
      <div class="card-head">
        <h2 class="serif">机房分布</h2>
        <span>{result.colos.length} 个机房</span>
      </div>
      <div class="map-head-tools">
        <RegionRow />
        <button
          type="button"
          class="icon-btn"
          title="放大地图"
          aria-label="放大地图"
          onclick={() => (store.mapOpen = true)}
        >
          <Icon name="maximize" size={15} />
        </button>
      </div>
    </div>
    <div class="map-workspace-grid">
      <div class="map-workspace-map">
        <MapCanvas
          {rows}
          selected={store.state?.config.regions ?? []}
          data={store.mapData}
          {maxCount}
          resetKey={store.mapResetTick}
          failed={store.mapFailed}
          ontoggle={(code) => store.queueToggleRegion(code)}
        />
        <p class="map-note">
          {rows.length ? '点击地图标记或列表选择机房，下次测试生效；悬停查看机房数据。' : '没有匹配的机房，清空搜索可以查看全部机房。'}
        </p>
        <div class="map-legend">
          {#if scale.length}
            <b>地区最低延迟 (ms)</b>
            {#each scale as item}
              <span class="legend-item c-{item.color}">
                <i></i>{item.color === 'high' ? '最高 ' : ''}{item.from === item.to ? item.from : `${item.from}–${item.to}`}
              </span>
            {/each}
          {/if}
          <span class="legend-size">圆点越大，可用 IP 越多</span>
        </div>
      </div>
      <ColoRanking />
    </div>
  </section>
{/if}
