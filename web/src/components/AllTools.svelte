<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  const result = $derived(store.state?.result ?? null);
  const matched = $derived(store.allView());
  const ccs = $derived(
    [...new Set((result?.rows ?? []).map((x) => x.cc).filter(Boolean))].sort(),
  );

  const sortOptions = [
    { key: 'address', label: '地址' },
    { key: 'colo', label: '机房' },
    { key: 'latency_ms', label: '延迟' },
    { key: 'loss', label: '失败率' },
    { key: 'jitter_ms', label: '抖动' },
    { key: 'http_ms', label: 'HTTP 耗时' },
    { key: 'speed_mbps', label: '速度' },
    { key: 'score', label: '评分' },
    { key: 'streak', label: '连续达标' },
  ];
  const sortValue = $derived(
    store.allSort.key ? `${store.allSort.key}:${store.allSort.dir}` : '',
  );

  function onSortSelect(e: Event) {
    const value = (e.currentTarget as HTMLSelectElement).value;
    if (!value) return;
    const [key, dir] = value.split(':');
    store.setAllSort(key, Number(dir));
  }
</script>

<div class="results-tools all-tools">
  <span class="match-count" role="status">匹配 {matched.length} / {result?.rows.length ?? 0} 条</span>
  <div class="field-search">
    <Icon name="search" size={14} />
    <input
      type="search"
      value={store.allQuery}
      placeholder="筛选地址、地区或来源"
      aria-label="筛选地址、地区或来源"
      oninput={(e) => {
        store.allQuery = e.currentTarget.value;
        store.resetAllPage();
      }}
    />
  </div>
  <select
    class="input select mobile-sort"
    aria-label="结果排序"
    value={sortValue}
    onchange={onSortSelect}
  >
    <option value="" disabled>排序</option>
    {#each sortOptions as opt}
      <option value="{opt.key}:1">{opt.label} ↑</option>
      <option value="{opt.key}:-1">{opt.label} ↓</option>
    {/each}
  </select>
  <select
    class="input select"
    aria-label="类型"
    value={store.allKind}
    onchange={(e) => {
      store.allKind = e.currentTarget.value;
      store.resetAllPage();
    }}
  >
    <option value="">全部类型</option>
    <option value="ip">官方段内 IP</option>
    <option value="proxy">反代 IP</option>
    <option value="domain">优选域名</option>
  </select>
  <select
    class="input select"
    aria-label="地区"
    value={store.allCc}
    onchange={(e) => {
      store.allCc = e.currentTarget.value;
      store.resetAllPage();
    }}
  >
    <option value="">全部地区</option>
    {#each ccs as cc}
      <option value={cc}>{cc}</option>
    {/each}
  </select>
  <label class="check" title="取消后还会显示没达标的，以及可用但没进决赛的地址">
    <input
      type="checkbox"
      checked={store.allStable}
      onchange={(e) => {
        store.allStable = e.currentTarget.checked;
        store.resetAllPage();
      }}
    />
    <span>只看达标</span>
  </label>
</div>
