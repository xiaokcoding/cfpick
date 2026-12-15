<script lang="ts">
  import { tick } from 'svelte';
  import { store } from '../lib/store.svelte';
  import { KIND, addrOf, formatSpeed, latCls, rowKey } from '../lib/format';
  import { copyText } from '../lib/clipboard';
  import Icon from './Icon.svelte';
  import Pagination from './Pagination.svelte';
  import SortTh from './SortTh.svelte';

  const picked = $derived(store.pickedView());
  const rows = $derived(picked.rows);
  const lines = $derived(picked.lines);
  const pages = $derived(Math.max(1, Math.ceil(rows.length / store.pickSize)));
  const current = $derived(Math.min(store.pickPage, pages));
  const pageRows = $derived(rows.slice((current - 1) * store.pickSize, current * store.pickSize));
  const maxSp = $derived(Math.max(1, ...rows.map((r) => r.speed_mbps ?? 0)));
  const targetTotal = $derived(store.state?.config.total ?? 0);
  const hint = $derived(
    rows.length < targetTotal
      ? `目标 ${targetTotal} 条，只有 ${rows.length} 条达标入选：可在「参数设置」里放宽延迟上限、同段 / 地区上限，或用「全量扫描」重测。`
      : '点击地址可单独复制，复制全部会包含所有分页的入选地址。',
  );

  async function copyLine(line: string | undefined) {
    if (!line) return;
    await copyText(line);
    store.toast('已复制：' + line);
  }

  async function scrollToCard() {
    await tick();
    const el = document.getElementById('results-card');
    if (el && el.getBoundingClientRect().top < 0) el.scrollIntoView({ block: 'start' });
  }

  function goPage(page: number) {
    store.pickPage = page;
    void scrollToCard();
  }

  function setSize(size: number) {
    store.pickSize = size;
    store.pickPage = 1;
  }
</script>

{#if store.showText}
  <div class="text-view">
    <textarea
      class="list-text"
      readonly
      rows="14"
      spellcheck="false"
      aria-label="优选列表文本"
      value={lines.join('\n')}
    ></textarea>
  </div>
{:else}
  <div class="table-scroll">
    <table class="data-table pick-table">
      <thead>
        <tr>
          <th class="r col-rank">#</th>
          <th>地址</th>
          <th>机房</th>
          <SortTh
            label="延迟"
            sortKey="latency_ms"
            sort={store.pickSort}
            onsort={(k) => store.sortPick(k)}
            cls="r"
            title="点击排序，复制顺序跟着变"
          />
          <SortTh
            label="抖动"
            sortKey="jitter_ms"
            sort={store.pickSort}
            onsort={(k) => store.sortPick(k)}
            cls="r"
          />
          <SortTh
            label="速度"
            sortKey="speed_mbps"
            sort={store.pickSort}
            onsort={(k) => store.sortPick(k)}
            cls="r"
          />
          <SortTh
            label="评分"
            sortKey="score"
            sort={store.pickSort}
            onsort={(k) => store.sortPick(k)}
            cls="r"
          />
          <th class="r col-act"></th>
        </tr>
      </thead>
      <tbody>
        {#each pageRows as x, i (rowKey(x))}
          {@const idx = (current - 1) * store.pickSize + i}
          <tr>
            <td class="r col-rank">{idx + 1}</td>
            <td class="col-addr">
              <button
                type="button"
                class="addr-btn"
                title="点击复制这一条"
                onclick={() => copyLine(lines[idx])}>{addrOf(x)}</button
              >
              <span class="addr-sub">{x.label} · {x.proxy ? '反代' : KIND[x.kind] || x.kind}</span>
            </td>
            <td class="col-colo"><b>{x.colo}</b><small>{x.cc}</small></td>
            <td class="r col-lat">
              <span class="lat lat-{latCls(x.latency_ms)}">{x.latency_ms.toFixed(0)} ms</span>
            </td>
            <td class="r col-jitter">{(x.jitter_ms || 0).toFixed(1)} ms</td>
            <td class="r col-speed">
              {#if x.speed_mbps != null}
                <span class="speed-cell">
                  <span class="meter"
                    ><i style="width:{Math.min(100, (x.speed_mbps / maxSp) * 100)}%"></i></span
                  >
                  <span class="speed-val">{formatSpeed(x.speed_mbps)} MB/s</span>
                </span>
              {:else}
                <span class="muted" title={x.speed_err || ''}>{x.speed_err ? '失败' : '未测'}</span>
              {/if}
            </td>
            <td class="r col-score">{x.score.toFixed(0)}</td>
            <td class="r col-act">
              <button
                type="button"
                class="icon-btn row-copy"
                aria-label="复制第 {idx + 1} 条"
                title="复制第 {idx + 1} 条"
                onclick={() => copyLine(lines[idx])}
              >
                <Icon name="copy" size={14} />
              </button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="8" class="table-empty">没有入选的地址</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
  <Pagination total={rows.length} page={store.pickPage} size={store.pickSize} sizes={[10, 20, 50]} onpage={goPage} onsize={setSize} />
{/if}
<div class="card-foot">{hint}</div>
