<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import { latencyColor, latencyScale } from '../lib/format';
  import Icon from './Icon.svelte';
  import MapCanvas from './MapCanvas.svelte';
  import RegionRow from './RegionRow.svelte';

  let dlg = $state<HTMLDialogElement | null>(null);

  $effect(() => {
    if (!store.mapOpen || !dlg) return;
    if (!dlg.open) dlg.showModal();
  });

  async function close() {
    store.mapOpen = false;
    await tick();
    if (dlg?.open) dlg.close();
  }

  function city(code: string): string {
    return store.mapData?.locations?.[code]?.[2] ?? '';
  }

  function onBackdrop(e: MouseEvent) {
    if (e.target === dlg) void close();
  }

  const rows = $derived(store.coloRows());
  const scale = $derived(latencyScale(rows.map((c) => c.best_ms)));
  const selected = $derived(store.state?.config.regions ?? []);
  const maxCount = $derived(
    Math.max(1, ...(store.state?.result?.colos ?? []).map((c) => c.count)),
  );
  function latColor(c: { best_ms: number }): string {
    return latencyColor(scale, c.best_ms);
  }
</script>

{#if store.mapOpen}
  <dialog
    class="map-dialog"
    bind:this={dlg}
    aria-label="机房分布地图"
    oncancel={(e) => {
      e.preventDefault();
      void close();
    }}
    onclick={onBackdrop}
  >
    <div class="map-dialog-inner">
      <div class="dialog-head">
        <div>
          <h2 class="serif">机房分布</h2>
          <p>点击标记或列表选择机房，下次测试生效。地图位置为近似值。</p>
        </div>
        <button type="button" class="icon-btn" aria-label="关闭地图" onclick={() => close()}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <RegionRow />
      <div class="map-dialog-tools">
        <div class="field-search">
          <Icon name="search" size={14} />
          <input
            type="search"
            value={store.coloQuery}
            placeholder="搜索机房、城市或地区"
            aria-label="搜索机房、城市或地区"
            oninput={(e) => store.setColoQuery(e.currentTarget.value)}
          />
        </div>
        <select
          class="input select"
          aria-label="机房排序"
          value={store.coloSort}
          onchange={(e) => (store.coloSort = e.currentTarget.value as 'count' | 'latency')}
        >
          <option value="count">可用 IP 从多到少</option>
          <option value="latency">最低延迟从低到高</option>
        </select>
        <span class="mute">匹配 {rows.length} / {store.state?.result?.colos.length ?? 0} 个机房</span>
      </div>
      <div class="map-dialog-body">
        <div class="map-dialog-map">
          <MapCanvas
            {rows}
            selected={selected}
            data={store.mapData}
            {maxCount}
            resetKey={store.mapResetTick}
            failed={store.mapFailed}
            ontoggle={(code) => store.queueToggleRegion(code)}
          />
          <div class="map-legend">
            <b>地区最低延迟 (ms)</b>
            {#each scale as item}
              <span class="legend-item c-{item.color}">
                <i></i>{item.color === 'high' ? '最高 ' : ''}{item.from === item.to ? item.from : `${item.from}–${item.to}`}
              </span>
            {/each}
            <span class="legend-size">圆点越大，可用 IP 越多</span>
          </div>
        </div>
        <div class="map-dialog-list">
          <div class="colo-axis"><span>机房</span><span>可用 IP</span><span>最低延迟</span></div>
          <div class="colo-scroll" role="region" aria-label="机房列表">
            {#each rows as c}
              <button
                type="button"
                class="colo-list-row"
                aria-pressed={selected.includes(c.colo)}
                onclick={() => store.queueToggleRegion(c.colo)}
              >
                <span class="colo-list-name"
                  ><i class="tick"></i><b>{c.colo}</b><small>{city(c.colo) || c.cc}</small></span
                >
                <span class="colo-list-count">{c.count.toLocaleString()}</span>
                <span class="colo-list-ms c-{latColor(c)}">{c.best_ms.toFixed(0)} ms</span>
              </button>
            {:else}
              <p class="colo-empty">没有匹配的机房</p>
            {/each}
          </div>
        </div>
      </div>
    </div>
  </dialog>
{/if}
