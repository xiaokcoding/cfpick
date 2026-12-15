<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import Chart from './Chart.svelte';

  const networks = $derived(store.state?.networks ?? []);
  const resultNetId = $derived(store.state?.result?.network?.id ?? '');
  const trendNetwork = $derived(
    networks.find((n) => n.id === store.trendNet) ||
      networks.find((n) => n.id === resultNetId) ||
      networks[0],
  );
  const pts = $derived(trendNetwork?.runs ?? []);

  let lastTrendTick = 0;
  $effect(() => {
    const tick = store.trendFocusTick;
    if (!tick || tick === lastTrendTick) return;
    lastTrendTick = tick;
    requestAnimationFrame(() => {
      document.getElementById('trend-card')?.scrollIntoView({ block: 'nearest' });
    });
  });
</script>

<div class="page-history">
  <div class="page-head">
    <div>
      <h1 class="serif">历史记录</h1>
      <p>按出口网络分别保存测试结果，切换网络后自动识别。</p>
    </div>
  </div>

  {#if networks.length === 0}
    <section class="c-card empty-card">
      <Icon name="history" size={30} />
      <h3 class="serif">还没有测试记录</h3>
      <p>完成首次测试后，可在这里对比不同网络的结果和变化趋势。</p>
      <button type="button" class="btn pri" onclick={() => store.showPage('result')}>
        前往优选测试 <Icon name="arrow" size={14} />
      </button>
    </section>
  {:else}
    <section class="c-card history-card">
      <div class="table-scroll">
        <table class="data-table hist-table">
          <thead>
            <tr>
              <th>网络</th>
              <th>上次测试</th>
              <th>方式</th>
              <th class="r">达标</th>
              <th class="r">已知段</th>
              <th>上次全量</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {#each networks as n (n.id)}
              <tr class:is-current={n.id === resultNetId}>
                <td>
                  <b>{n.name}</b>
                  <small class="net-id">{n.id}</small>
                </td>
                <td>{store.ago(n.last_run)}</td>
                <td>
                  <span class="chip {n.mode === 'full' ? 'cat-domain' : 'cat-official'}">
                    {n.mode === 'full' ? '全量扫描' : n.mode === 'quick' ? '日常复测' : '—'}
                  </span>
                </td>
                <td class="r">{n.stable}</td>
                <td class="r">{n.segs}</td>
                <td>{store.ago(n.last_full)}</td>
                <td class="r hist-actions">
                  <button type="button" class="btn sm" onclick={() => store.viewNetwork(n.id)}>查看结果</button>
                  <button type="button" class="btn sm" onclick={() => store.showTrend(n.id)}>走势</button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>

    <section class="c-card trend-card" id="trend-card">
      <div class="card-head">
        <h2 class="serif">测试趋势</h2>
        <span>{trendNetwork?.name} · 最近 {pts.length} 次</span>
      </div>
      {#if pts.length}
        <div class="charts-grid">
          <Chart
            {pts}
            series={[
              { k: 'avg_ms', name: '平均延迟', color: 'var(--text)' },
              { k: 'best_ms', name: '最低延迟', color: 'var(--accent)' },
            ]}
            unit="毫秒"
          />
          <Chart {pts} series={[{ k: 'avg_speed', name: '平均速度', color: 'var(--accent)' }]} unit="MB/s" />
          <Chart {pts} series={[{ k: 'stable', name: '达标数量', color: 'var(--accent)' }]} unit="个" />
        </div>
      {:else}
        <p class="muted">这个网络还没有走势数据，再测一次就有了。</p>
      {/if}
    </section>
  {/if}
</div>
