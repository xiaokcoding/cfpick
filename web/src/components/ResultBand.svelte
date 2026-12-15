<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { formatSpeed } from '../lib/format';

  const result = $derived(store.state?.result ?? null);
  const picked = $derived(store.pickedView().rows);
  const total = $derived(store.state?.config.total ?? 0);

  const metrics = $derived.by(() => {
    if (!result) {
      return [
        { label: '入选条数', value: '—', unit: `/ ${total}`, sub: '' },
        { label: '平均延迟', value: '—', unit: 'ms', sub: '' },
        { label: '平均速度', value: '—', unit: 'MB/s', sub: '' },
        { label: '达标地址', value: '—', unit: '个', sub: '' },
        { label: '本次用时', value: '—', unit: '秒', sub: '' },
      ];
    }
    const lat = picked.map((x) => x.latency_ms);
    const sp = picked.map((x) => x.speed_mbps).filter((v): v is number => v != null);
    const avg = (a: number[]) => (a.length ? a.reduce((s, v) => s + v, 0) / a.length : null);
    const avgLat = avg(lat);
    const avgSp = avg(sp);
    const st = result.stats;
    return [
      {
        label: '入选条数',
        value: String(picked.length),
        unit: `/ ${total}`,
        sub: `域名 ${picked.filter((x) => x.kind === 'domain').length} · 反代 ${picked.filter((x) => x.proxy).length}`,
      },
      {
        label: '平均延迟',
        value: avgLat != null ? avgLat.toFixed(0) : '—',
        unit: 'ms',
        sub: lat.length ? `最低 ${Math.min(...lat).toFixed(0)} ms` : '',
      },
      {
        label: '平均速度',
        value: avgSp != null ? formatSpeed(avgSp) : '—',
        unit: 'MB/s',
        sub: sp.length ? `最高 ${formatSpeed(Math.max(...sp))} · 已测 ${sp.length} 条` : '还没有测速',
      },
      {
        label: '达标地址',
        value: String(result.rows.filter((x) => x.stable).length),
        unit: '个',
        sub: `决赛 ${st.finalists} · 可用 ${st.verified}`,
      },
      {
        label: '本次用时',
        value: String(Math.round(result.secs)),
        unit: '秒',
        sub: `候选 ${st.candidates}`,
      },
    ];
  });
</script>

<div class="band" class:empty={!result}>
  {#each metrics as m}
    <div class="band-cell">
      <span class="band-label">{m.label}</span>
      <b class="serif band-value">{m.value}<small>{m.unit}</small></b>
      {#if m.sub}
        <span class="band-sub">{m.sub}</span>
      {:else}
        <span class="band-sub">&nbsp;</span>
      {/if}
    </div>
  {/each}
</div>
