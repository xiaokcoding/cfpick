<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import MapCanvas from './MapCanvas.svelte';
  import MapLegend from './MapLegend.svelte';
  import RegionRow from './RegionRow.svelte';
  import ColoRanking from './ColoRanking.svelte';

  const result = $derived(store.state?.result ?? null);
  const rows = $derived(store.coloRows());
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
          class="icon-btn sm"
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
          maxCount={store.maxColoCount}
          resetKey={store.mapResetTick}
          failed={store.mapFailed}
          ontoggle={(code) => store.queueToggleRegion(code)}
        />
        <p class="map-note">
          {rows.length ? '点击地图标记或列表选择机房，下次测试生效；悬停查看机房数据。' : '没有匹配的机房，清空搜索可以查看全部机房。'}
        </p>
        <MapLegend showTiers={rows.length > 0} />
      </div>
      <ColoRanking />
    </div>
  </section>
{/if}
