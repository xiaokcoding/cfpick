<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import MapCanvas from './MapCanvas.svelte';
  import MapLegend from './MapLegend.svelte';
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

  function onBackdrop(e: MouseEvent) {
    if (e.target === dlg) void close();
  }

  const rows = $derived(store.coloRows());
</script>

{#if store.mapOpen}
  <dialog
    class="map-dialog"
    bind:this={dlg}
    aria-label="全球机房分布放大视图"
    oncancel={(e) => {
      e.preventDefault();
      void close();
    }}
    onclick={onBackdrop}
  >
    <div class="map-dialog-inner">
      <div class="map-dialog-head">
        <div class="map-dialog-title">
          <h2>机房分布</h2>
          <span>{rows.length} 个机房 · 点击标记可勾选下次测试地区，滚轮或按钮缩放地图</span>
        </div>
        <div class="map-dialog-right">
          <RegionRow />
          <button type="button" class="icon-btn" aria-label="关闭放大地图" title="关闭 (Esc)" onclick={() => close()}>
            <Icon name="close" size={18} />
          </button>
        </div>
      </div>

      <div class="map-dialog-stage">
        <MapCanvas
          {rows}
          selected={store.state?.config.regions ?? []}
          data={store.mapData}
          maxCount={store.maxColoCount}
          resetKey={store.mapResetTick}
          failed={store.mapFailed}
          ontoggle={(code) => store.queueToggleRegion(code)}
        />
      </div>

      <MapLegend showTiers={rows.length > 0} />
    </div>
  </dialog>
{/if}
