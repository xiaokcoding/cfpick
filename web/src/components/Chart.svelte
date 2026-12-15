<script lang="ts">
  import type { RunPoint } from '../lib/types';

  type SeriesKey = 'avg_ms' | 'best_ms' | 'avg_speed' | 'stable';

  let {
    pts,
    series,
    unit,
  }: {
    pts: RunPoint[];
    series: { k: SeriesKey; name: string; color: string }[];
    unit: string;
  } = $props();

  const W = 330;
  const H = 150;
  const L = 38;
  const R = 10;
  const T = 10;
  const B = 22;

  const values = $derived(
    series.flatMap((s) =>
      pts.map((p) => p[s.k]).filter((v): v is number => v != null && Number.isFinite(v)),
    ),
  );
  const max = $derived(values.length ? Math.max(...values) * 1.1 || 1 : 1);
  const n = $derived(pts.length);
  const px = (i: number) => L + (n > 1 ? i / (n - 1) : 0.5) * (W - L - R);
  const py = (v: number) => T + (1 - v / max) * (H - T - B);
  const grids = $derived(
    [0, 0.5, 1].map((f) => ({
      y: py(max * f),
      label: (max * f).toFixed(max < 10 ? 1 : 0),
    })),
  );
  const lines = $derived(
    series.map((s) => ({
      ...s,
      points: pts
        .map((p, i) => {
          const v = p[s.k];
          return v == null ? null : ([px(i), py(v)] as [number, number]);
        })
        .filter((p): p is [number, number] => p != null),
    })),
  );
  const startLabel = $derived(pts.length ? fmtDate(pts[0].t) : '');
  const endLabel = $derived(pts.length ? fmtDate(pts[pts.length - 1].t) : '');

  function fmtDate(ts: number): string {
    const t = new Date(ts * 1000);
    const pad = (x: number) => String(x).padStart(2, '0');
    return `${t.getMonth() + 1}/${t.getDate()} ${pad(t.getHours())}:${pad(t.getMinutes())}`;
  }
</script>

{#if !values.length}
  <figure class="chart-figure muted">{series[0].name}暂无数据</figure>
{:else}
  <figure class="chart-figure">
    <figcaption class="chart-legend">
      {#each series as s, i}
        {#if i > 0}<span class="legend-gap">　</span>{/if}
        <span class="legend-swatch" style="color:{s.color}">■</span> {s.name}
      {/each}
      （{unit}）
    </figcaption>
    <svg class="chart-svg" viewBox="0 0 {W} {H}" role="img" aria-label="{series.map((s) => s.name).join('、')}（{unit}）">
      {#each grids as g}
        <line x1={L} x2={W - R} y1={g.y} y2={g.y} stroke="currentColor" opacity="0.15" />
        <text x={L - 6} y={g.y + 4} text-anchor="end" font-size="12.5" fill="currentColor" opacity="0.7">{g.label}</text>
      {/each}
      {#each lines as line}
        <polyline
          fill="none"
          stroke={line.color}
          stroke-width="2"
          stroke-linejoin="round"
          stroke-linecap="round"
          points={line.points.map((p) => p.join(',')).join(' ')}
        />
        {#each line.points as p}
          <circle cx={p[0]} cy={p[1]} r="2.5" fill={line.color} />
        {/each}
      {/each}
      <text x={L} y={H - 5} font-size="12.5" fill="currentColor" opacity="0.7">{startLabel}</text>
      <text x={W - R} y={H - 5} text-anchor="end" font-size="12.5" fill="currentColor" opacity="0.7">{endLabel}</text>
    </svg>
  </figure>
{/if}
