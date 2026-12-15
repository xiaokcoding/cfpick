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

  function modeLabel(mode: string): string {
    return mode === 'full' ? '全量扫描' : mode === 'quick' ? '日常复测' : '—';
  }

  function absTime(ts: number): string {
    const d = new Date(ts * 1000);
    const pad = (x: number) => String(x).padStart(2, '0');
    return `${d.getMonth() + 1}/${d.getDate()} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function fullTime(ts: number): string {
    if (!ts) return '—';
    return new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false });
  }

  let lastTrendTick = 0;
  $effect(() => {
    const tick = store.trendFocusTick;
    if (!tick || tick === lastTrendTick) return;
    lastTrendTick = tick;
    requestAnimationFrame(() => {
      document.getElementById('trend-card')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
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
    {#each networks as n (n.id)}
      <section class="c-card history-card" class:is-trend={n.id === trendNetwork?.id}>
        <div class="net-head">
          <div class="net-title">
            <h2 class="serif">{n.name}</h2>
            <small class="net-id">{n.id}</small>
          </div>
          <div class="hist-actions">
            <button type="button" class="btn sm" onclick={() => store.viewNetwork(n.id)}>
              查看结果
            </button>
            <button
              type="button"
              class="btn sm"
              class:trend-active={n.id === trendNetwork?.id}
              aria-pressed={n.id === trendNetwork?.id}
              onclick={() => store.showTrend(n.id)}
            >
              走势
            </button>
          </div>
        </div>

        <div class="net-meta">
          <span>上次测试 <b title={fullTime(n.last_run)}>{store.ago(n.last_run)}</b></span>
          <span>
            方式
            <span class="chip {n.mode === 'full' ? 'cat-domain' : 'cat-official'}">
              {modeLabel(n.mode)}
            </span>
          </span>
          <span>达标 <b>{n.stable}</b></span>
          <span>已知段 <b>{n.segs}</b></span>
          <span>上次全量 <b title={fullTime(n.last_full)}>{store.ago(n.last_full)}</b></span>
        </div>

        <div class="records-head">
          <b>测试记录</b>
          <small>共 {n.history.length} 次</small>
        </div>

        {#if n.history.length}
          <div class="table-scroll">
            <table class="data-table hist-record-table">
              <thead>
                <tr>
                  <th>时间</th>
                  <th>方式</th>
                  <th class="r">达标</th>
                  <th class="r">结果</th>
                  <th class="r">用时</th>
                  <th class="r">操作</th>
                </tr>
              </thead>
              <tbody>
                {#each n.history as r (r.started)}
                  <tr class:is-current={r.started === n.last_run && r.available}>
                    <td title={fullTime(r.started)}>
                      {store.ago(r.started)}
                      <small class="record-time">{absTime(r.started)}</small>
                      {#if r.started === n.last_run}
                        <span class="chip record-latest">最新</span>
                      {/if}
                    </td>
                    <td>
                      <span class="chip {r.mode === 'full' ? 'cat-domain' : 'cat-official'}">
                        {modeLabel(r.mode)}
                      </span>
                    </td>
                    <td class="r">{r.stable}</td>
                    <td class="r">{r.available ? `${r.rows} 条` : '—'}</td>
                    <td class="r">{r.secs ? `${Math.round(r.secs)} 秒` : '—'}</td>
                    <td class="record-actions-cell">
                      {#if r.available}
                        <button
                          type="button"
                          class="btn sm"
                          onclick={() =>
                            store.viewNetwork(n.id, r.started === n.last_run ? null : r.started)}
                        >
                          查看结果
                        </button>
                      {:else}
                        <span
                          class="record-legacy"
                          title="旧版本只保存了这次运行的概况，没有完整结果"
                        >
                          仅概况
                        </span>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else}
          <p class="muted">这个网络还没有记录，再测一次就有了。</p>
        {/if}
      </section>
    {/each}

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
