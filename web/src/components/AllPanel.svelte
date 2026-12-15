<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import { KIND, addrOf, formatSpeed, latCls, rowKey } from '../lib/format';
  import type { Row } from '../lib/types';
  import Icon from './Icon.svelte';
  import Pagination from './Pagination.svelte';
  import SortTh from './SortTh.svelte';

  const result = $derived(store.state?.result ?? null);
  const rows = $derived(store.allView());
  const pages = $derived(Math.max(1, Math.ceil(rows.length / store.allSize)));
  const current = $derived(Math.min(store.allPage, pages));
  const pageRows = $derived(rows.slice((current - 1) * store.allSize, current * store.allSize));
  const pickedSet = $derived(new Set(store.state?.picked ?? []));
  let expanded = $state<string[]>([]);

  function speedInfo(x: Row): string {
    return (
      (x.speed_source || '旧记录未保存测速地址') +
      (x.speed_at ? '；记录时间 ' + new Date(x.speed_at * 1000).toLocaleString() : '') +
      (x.speed_bytes
        ? '；有效样本 ' +
          (x.speed_bytes / 1048576).toFixed(2) +
          ' MiB / ' +
          x.speed_secs.toFixed(2) +
          ' 秒；结束方式 ' +
          (x.speed_end || '未知')
        : '')
    );
  }

  function toggleDetail(key: string) {
    if (expanded.includes(key)) expanded = expanded.filter((k) => k !== key);
    else expanded = [...expanded, key];
  }

  async function scrollToCard() {
    await tick();
    const el = document.getElementById('results-card');
    if (el && el.getBoundingClientRect().top < 0) el.scrollIntoView({ block: 'start' });
  }

  function goPage(page: number) {
    store.allPage = page;
    void scrollToCard();
  }

  function setSize(size: number) {
    store.allSize = size;
    store.allPage = 1;
  }
</script>

<div class="table-scroll">
  <table class="data-table all-table">
    <thead>
      <tr>
        <th>状态</th>
        <SortTh label="地址" sortKey="address" sort={store.allSort} onsort={(k) => store.sortAll(k)} />
        <SortTh label="机房" sortKey="colo" sort={store.allSort} onsort={(k) => store.sortAll(k)} />
        <SortTh
          label="延迟"
          sortKey="latency_ms"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
        />
        <SortTh
          label="失败率"
          sortKey="loss"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
          title="TCP 握手失败次数占比，不是 ICMP 丢包率"
        />
        <SortTh
          label="抖动"
          sortKey="jitter_ms"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
          title="决赛复测里各次握手延迟的波动"
        />
        <SortTh
          label="HTTP 耗时"
          sortKey="http_ms"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
          title="TCP / TLS 建连到收到完整 HTTP 响应头的耗时"
        />
        <SortTh
          label="速度"
          sortKey="speed_mbps"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
        />
        <SortTh
          label="评分"
          sortKey="score"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
        />
        <SortTh
          label="连续达标"
          sortKey="streak"
          sort={store.allSort}
          onsort={(k) => store.sortAll(k)}
          cls="r"
          title="连续多少次测试都达标"
        />
        <th class="r">详情</th>
      </tr>
    </thead>
    <tbody>
      {#each pageRows as x, i (rowKey(x))}
        {@const key = rowKey(x)}
        {@const open = expanded.includes(key)}
        {@const picked = pickedSet.has(key)}
        <tr class:off={!x.stable}>
          <td class="col-status">
            {#if picked}
              <span class="chip ok">入选</span>
            {:else if x.stable}
              <span class="chip">达标</span>
            {:else if x.extra}
              <span class="muted">备选</span>
            {:else}
              <span class="muted">未达标</span>
            {/if}
          </td>
          <td class="col-addr">
            <span class="mono">{addrOf(x)}</span>
            <span class="addr-sub">
              {x.label} · {x.proxy ? '反代' : KIND[x.kind] || x.kind}
            </span>
          </td>
          <td class="col-colo"><b>{x.colo}</b><small>{x.cc}</small></td>
          <td class="r col-lat">
            <span class="lat lat-{latCls(x.latency_ms)}">{x.latency_ms.toFixed(0)} ms</span>
          </td>
          <td class="r">{x.extra ? '' : `${(x.loss * 100).toFixed(0)}%`}</td>
          <td class="r">{x.extra ? '' : `${(x.jitter_ms || 0).toFixed(1)} ms`}</td>
          <td class="r">{x.http_ms != null ? `${x.http_ms.toFixed(0)} ms` : ''}</td>
          <td class="r col-speed">
            {#if x.speed_mbps != null}
              <span title={speedInfo(x)}>{formatSpeed(x.speed_mbps)} MB/s</span>
            {:else if x.speed_err}
              <span class="muted" title={x.speed_err}>失败</span>
            {:else}
              <span class="muted">未测</span>
            {/if}
          </td>
          <td class="r col-score">{x.extra ? '' : x.score.toFixed(0)}</td>
          <td class="r">{x.streak} 次</td>
          <td class="r">
            <button
              type="button"
              class="btn sm ghost detail-toggle"
              aria-expanded={open}
              aria-controls={`detail-${i}`}
              onclick={() => toggleDetail(key)}>{open ? '收起' : '展开'}</button
            >
          </td>
        </tr>
        {#if open}
          <tr class="detail-row" id={`detail-${i}`}>
            <td colspan="11">
              <div class="detail-grid">
                <div><b>来源</b> {x.sources.join('、') || '—'}</div>
                <div>
                  <b>备注</b> {x.note || (x.unstable_seg ? '所在段不稳定' : '—')}
                  {#if x.kind === 'domain'}
                    <span
                      class="muted"
                      title="要求所有纳入检测的解析端点都通过 HTTP 验证；延迟为端点均值，测速使用延迟最佳的代表端点"
                    >
                      端点 {x.resolved_ok}/{x.resolved} 可用</span
                    >
                  {/if}
                </div>
                <div>
                  <b>测速</b> {x.speed_err || (x.speed_mbps != null ? speedInfo(x) : '未测')}
                </div>
              </div>
            </td>
          </tr>
        {/if}
      {:else}
        <tr><td colspan="11" class="table-empty">没有符合条件的行</td></tr>
      {/each}
    </tbody>
  </table>
</div>
<Pagination total={rows.length} page={store.allPage} size={store.allSize} sizes={[10, 20, 50]} onpage={goPage} onsize={setSize} />
{#if result}
  <div class="stats-line">
    <span>候选 <b>{result.stats.candidates}</b></span>
    <span>TCP 通 <b>{result.stats.tcp_ok}</b></span>
    <span>真正可用 <b>{result.stats.verified}</b></span>
    <span>进决赛 <b>{result.stats.finalists}</b></span>
    <span>已测速 <b>{result.stats.speed_tested}</b></span>
    <span>官方段 <b>{result.stats.segs_scanned}</b>/{result.stats.segs_total}（跳过已知不可用 {result.stats.segs_skipped_dead}）</span>
  </div>
{/if}
