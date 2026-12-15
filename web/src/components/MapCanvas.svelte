<script lang="ts">
  import type { ColoStat, MapData } from '../lib/types';
  import { latencyColor, latencyScale } from '../lib/format';
  import Icon from './Icon.svelte';

  interface Pin {
    colo: string;
    cc: string;
    count: number;
    best: number;
    x: number;
    y: number;
    d: number;
    color: string;
    place: string;
    metrics: string;
  }

  let {
    rows,
    selected,
    data,
    maxCount,
    resetKey,
    failed = false,
    ontoggle,
  }: {
    rows: ColoStat[];
    selected: string[];
    data: MapData | null;
    maxCount: number;
    resetKey: number;
    failed?: boolean;
    ontoggle: (code: string) => void;
  } = $props();

  let viewport = $state<HTMLDivElement | null>(null);
  let zoom = $state(1);
  let panX = $state(0);
  let panY = $state(0);
  let tip = $state<{ x: number; y: number; place: string; metrics: string; color: string } | null>(null);
  let drag: { id: number; x: number; y: number; panX: number; panY: number } | null = null;

  const regionNames =
    typeof Intl !== 'undefined' && 'DisplayNames' in Intl
      ? new Intl.DisplayNames('zh-CN', { type: 'region' })
      : null;

  $effect(() => {
    resetKey;
    zoom = 1;
    panX = 0;
    panY = 0;
    tip = null;
  });

  const locations = $derived(data?.locations ?? null);
  const land = $derived(data?.land ?? null);
  const regions = $derived.by(() => {
    const map = new Map<string, { best: number; rooms: number; ips: number }>();
    for (const c of rows) {
      const r = map.get(c.cc) || { best: Infinity, rooms: 0, ips: 0 };
      r.best = Math.min(r.best, c.best_ms);
      r.rooms++;
      r.ips += c.count;
      map.set(c.cc, r);
    }
    return map;
  });
  const roomScale = $derived(latencyScale(rows.map((c) => c.best_ms)));
  const regionScale = $derived(latencyScale([...regions.values()].map((r) => r.best)));

  const pins = $derived.by(() => {
    if (!locations) return [];
    const out: Pin[] = [];
    const max = Math.max(1, maxCount);
    for (const c of [...rows].sort((a, b) => b.count - a.count)) {
      const p = locations[c.colo];
      if (!p) continue;
      const [lon, lat] = p;
      const ratio = Math.log1p(c.count) / Math.log1p(max);
      out.push({
        colo: c.colo,
        cc: c.cc,
        count: c.count,
        best: c.best_ms,
        x: ((lon + 180) / 360) * 100,
        y: ((86 - lat) / 146) * 100,
        d: 6 + ratio * 14,
        color: latencyColor(roomScale, c.best_ms),
        place: [c.colo, p[2], c.cc].filter(Boolean).join(' · '),
        metrics: `可用 IP ${c.count.toLocaleString()} · 最低延迟 ${c.best_ms.toFixed(0)} ms`,
      });
    }
    return out;
  });
  const missing = $derived(rows.length - pins.length);
  const statusText = $derived(
    failed
      ? '底图加载失败，可使用机房列表'
      : !locations
        ? '正在加载地图…'
        : rows.length
          ? `已标注 ${pins.length} 个机房${missing ? ' · ' + missing + ' 个未定位' : ''}`
          : '没有匹配的机房',
  );

  function landClass(cc: string): string {
    const r = regions.get(cc);
    return r ? `c-${latencyColor(regionScale, r.best)}` : '';
  }

  function moveTo(scale: number, x: number, y: number) {
    zoom = Math.max(1, Math.min(12, scale));
    panX = Math.min(0, Math.max(1 - zoom, x));
    panY = Math.min(0, Math.max(1 - zoom, y));
    tip = null;
  }

  function zoomAt(factor: number, x = 0.5, y = 0.5) {
    const next = Math.max(1, Math.min(12, zoom * factor));
    moveTo(next, x - ((x - panX) * next) / zoom, y - ((y - panY) * next) / zoom);
  }

  function onPlaneClick(e: MouseEvent) {
    if (zoom !== 1 || (e.target as Element).closest('.pin')) return;
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    zoomAt(2.5, (e.clientX - rect.left) / rect.width, (e.clientY - rect.top) / rect.height);
  }

  function onPointerDown(e: PointerEvent) {
    if (zoom === 1 || e.button !== 0 || !e.isPrimary) return;
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, panX, panY };
  }

  function onPointerMove(e: PointerEvent) {
    if (!drag || drag.id !== e.pointerId) return;
    const plane = e.currentTarget as HTMLElement;
    const dx = e.clientX - drag.x;
    const dy = e.clientY - drag.y;
    if (!plane.hasPointerCapture(e.pointerId)) {
      if (Math.hypot(dx, dy) < 4) return;
      plane.setPointerCapture(e.pointerId);
    }
    if (!viewport) return;
    moveTo(zoom, drag.panX + dx / viewport.clientWidth, drag.panY + dy / viewport.clientHeight);
  }

  function onPointerUp() {
    drag = null;
  }

  function showPinTip(e: Event, p: Pin) {
    if (!viewport) return;
    const box = viewport.getBoundingClientRect();
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    tip = { x: r.left + r.width / 2 - box.left, y: r.top - box.top, place: p.place, metrics: p.metrics, color: p.color };
  }

  function showLandTip(e: PointerEvent) {
    const target = e.target as SVGPathElement;
    const cc = target?.dataset?.cc;
    if (!cc || !viewport) return;
    const r = regions.get(cc);
    if (!r) return;
    const box = viewport.getBoundingClientRect();
    const place = regionNames && cc.length === 2 ? `${regionNames.of(cc)} · ${cc}` : cc;
    tip = {
      x: e.clientX - box.left,
      y: e.clientY - box.top,
      place,
      metrics: `${r.rooms} 个机房 · 可用 IP ${r.ips.toLocaleString()} · 最低延迟 ${r.best.toFixed(0)} ms`,
      color: latencyColor(regionScale, r.best),
    };
  }

  function hideTip() {
    tip = null;
  }
</script>

<div class="world" class:zoomed={zoom > 1} bind:this={viewport} role="group" aria-label="全球机房地图">
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="map-plane"
    style="transform:translate({panX * 100}%,{panY * 100}%) scale({zoom}); --inverse:{1 / zoom}"
    onclick={onPlaneClick}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onlostpointercapture={onPointerUp}
  >
    <svg class="geography" viewBox="0 0 1080 511" preserveAspectRatio="none" aria-hidden="true">
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <g onpointermove={showLandTip} onpointerout={hideTip}>
        {#each Object.entries(land ?? {}) as [cc, d]}
          <path data-cc={cc} class={landClass(cc)} vector-effect="non-scaling-stroke" {d} />
        {/each}
      </g>
    </svg>
    <div class="markers">
      {#each pins as p (p.colo)}
        <button
          type="button"
          class="pin c-{p.color}"
          aria-pressed={selected.includes(p.colo)}
          aria-label="{p.place} {p.metrics}"
          tabindex="-1"
          style="left:{p.x}%;top:{p.y}%;--diameter:{p.d}px"
          onclick={(e) => {
            e.stopPropagation();
            ontoggle(p.colo);
          }}
          onpointerenter={(e) => showPinTip(e, p)}
          onpointerleave={hideTip}
        ></button>
      {/each}
    </div>
  </div>
  <div class="map-actions" role="group" aria-label="地图缩放">
    <button
      type="button"
      title="放大地图"
      aria-label="放大地图"
      disabled={zoom >= 12}
      onclick={() => zoomAt(1.6)}>+</button
    >
    <button
      type="button"
      title="缩小地图"
      aria-label="缩小地图"
      disabled={zoom <= 1}
      onclick={() => zoomAt(1 / 1.6)}>−</button
    >
    <button type="button" title="重置地图" aria-label="重置地图" onclick={() => moveTo(1, 0, 0)}>
      <Icon name="target" size={15} />
    </button>
  </div>
  <span class="geo-status" role="status">{statusText}</span>
  {#if tip}
    <div
      class="geo-tip c-{tip.color}"
      style="left:clamp(86px, {tip.x}px, calc(100% - 86px)); top:{tip.y}px; transform:translate(-50%, {tip.y > 84 ? 'calc(-100% - 12px)' : '12px'});"
      role="tooltip"
    >
      <b>{tip.place}</b><small>{tip.metrics}</small>
    </div>
  {/if}
</div>
