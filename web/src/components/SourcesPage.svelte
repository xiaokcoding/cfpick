<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { CAT, STATE_LABEL } from '../lib/format';
  import type { Source, SourceStatus } from '../lib/types';
  import Icon from './Icon.svelte';
  import Pagination from './Pagination.svelte';

  const info = $derived(store.sourceFilter());
  const list = $derived(info.list);
  const matches = $derived(info.matches);
  const families = $derived(info.families);
  const counts = $derived(info.counts);
  const enabledCount = $derived(list.filter((s) => s.enabled).length);
  const pages = $derived(Math.max(1, Math.ceil(matches.length / store.srcSize)));
  const current = $derived(Math.min(store.srcPage, pages));
  const pageIndices = $derived(matches.slice((current - 1) * store.srcSize, current * store.srcSize));
  const selectedOnPage = $derived(pageIndices.filter((i) => store.srcSelected.includes(i)).length);
  let selectAllBox = $state<HTMLInputElement | null>(null);
  const allChecked = $derived(pageIndices.length > 0 && selectedOnPage === pageIndices.length);
  const someChecked = $derived(selectedOnPage > 0 && selectedOnPage < pageIndices.length);

  $effect(() => {
    if (selectAllBox) {
      selectAllBox.indeterminate = someChecked;
      selectAllBox.checked = allChecked;
    }
  });

  const familiesList: { id: 'ipv4' | 'ipv6' | ''; label: string }[] = [
    { id: 'ipv4', label: 'IPv4 / 通用' },
    { id: 'ipv6', label: 'IPv6' },
    { id: '', label: '全部协议' },
  ];
  const categories = [['', '全部来源'], ...Object.entries(CAT)] as [string, string][];

  function setFamily(family: 'ipv4' | 'ipv6' | '') {
    if (store.srcFamily === family) return;
    store.srcFamily = family;
    store.filterSources();
  }

  function setCategory(category: string) {
    store.srcCategory = category;
    store.filterSources();
  }

  function statusOf(s: Source): { st?: SourceStatus; color: string; label: string } {
    const st = store.srcStatus[s.name];
    const color = !st || st.state === 'skipped' ? '' : ['failed', 'stale'].includes(st.state) ? 'bad' : 'ok';
    const label = st ? STATE_LABEL[st.state] || st.state : s.url ? '待抓取' : '内置';
    return { st, color, label };
  }

  function summaryOf(s: Source): string {
    return s.url || (s.items || []).join('、');
  }

  function countOf(s: Source): number | undefined {
    const st = store.srcStatus[s.name];
    return st ? st.count : s.items?.length;
  }

  async function onToggleEnabled(e: Event, index: number) {
    const input = e.currentTarget as HTMLInputElement;
    const ok = await store.setSourceEnabled(index, input.checked);
    if (!ok) input.checked = !input.checked;
  }

  async function onSelectPage(e: Event) {
    store.setPageSourcesSelected(pageIndices, (e.currentTarget as HTMLInputElement).checked);
  }

  async function goPage(page: number) {
    store.srcPage = page;
  }

  function setSize(size: number) {
    store.srcSize = size;
    store.srcPage = 1;
  }
</script>

<div class="page-sources">
  <div class="page-head">
    <div>
      <h1 class="serif">来源管理</h1>
      <p>共 {list.length} 个来源，启用 {enabledCount} 个 · 抓取失败时会使用上次成功的结果。</p>
    </div>
    <div class="page-actions">
      <button type="button" class="btn pri" onclick={() => store.openSourceDialog(-1)}>
        <Icon name="plus" size={14} />添加来源
      </button>
      <button type="button" class="btn" onclick={() => store.openImportDialog()}>手动导入</button>
      <button type="button" class="btn" onclick={() => store.resetSources()}>恢复内置清单</button>
    </div>
  </div>

  <section class="c-card source-panel">
    <div class="source-toolbar">
      <div class="seg seg-sm" role="group" aria-label="来源协议">
        {#each familiesList as f}
          <button type="button" aria-pressed={store.srcFamily === f.id} onclick={() => setFamily(f.id)}>
            {f.label} <span class="seg-count">{families[f.id] ?? 0}</span>
          </button>
        {/each}
      </div>
      <nav class="category-tabs" aria-label="来源类别">
        {#each categories as [key, label]}
          <button type="button" aria-pressed={store.srcCategory === key} onclick={() => setCategory(key)}>
            {label}<span>{counts[key] || 0}</span>
          </button>
        {/each}
      </nav>
    </div>

    <div class="source-filters">
      <div class="field-search">
        <Icon name="search" size={14} />
        <input
          type="search"
          value={store.srcQuery}
          placeholder="搜索来源名称、网址或内容"
          aria-label="搜索来源名称、网址或内容"
          oninput={(e) => {
            store.srcQuery = e.currentTarget.value;
            store.filterSources();
          }}
        />
      </div>
      <select
        class="input select"
        aria-label="启用状态"
        value={store.srcEnabled}
        onchange={(e) => {
          store.srcEnabled = e.currentTarget.value;
          store.filterSources();
        }}
      >
        <option value="">全部状态</option>
        <option value="true">已启用</option>
        <option value="false">已停用</option>
      </select>
      <span class="match-count" role="status">
        {matches.length === families[store.srcFamily] ? '' : `${matches.length} 个匹配`}
      </span>
      <label class="check select-all">
        <input
          type="checkbox"
          bind:this={selectAllBox}
          disabled={!pageIndices.length}
          onchange={onSelectPage}
        />
        <span>全选本页</span>
      </label>
    </div>

    <div class="source-head" aria-hidden="true">
      <span></span>
      <span>来源名称与地址</span>
      <span>类别</span>
      <span>缓存</span>
      <span>状态</span>
      <span>启用</span>
      <span></span>
    </div>

    <div id="source-grid" class="source-grid">
      {#each pageIndices as i (i)}
        {@const s = list[i]}
        {@const st = statusOf(s)}
        <div class="source-row" class:selected={store.srcSelected.includes(i)}>
          <input
            type="checkbox"
            class="src-select"
            aria-label={`选择 ${s.name}`}
            checked={store.srcSelected.includes(i)}
            onchange={(e) => store.toggleSourceSelected(i, e.currentTarget.checked)}
          />
          <div class="source-main">
            <button
              type="button"
              class="source-title"
              title={`编辑 ${s.name}`}
              onclick={() => store.openSourceDialog(i)}>{s.name}</button
            >
            <div class="source-url mono" title={summaryOf(s).slice(0, 320)}
              >{summaryOf(s).slice(0, 320)}</div
            >
          </div>
          <div class="source-kind">
            <span class="chip cat-{s.category}">{CAT[s.category]}</span>
            {#if s.ipv6}
              <span class="chip">IPv6</span>
            {/if}
          </div>
          <div class="source-cache">
            {s.url ? `${s.ttl_hours} 小时` : '内置清单'}
            <small>{countOf(s) == null ? '' : `${countOf(s)} 项`}</small>
          </div>
          <div class="source-state">
            <span class="chip {st.color}" title={st.st?.error || ''}>{st.label}</span>
            <small>{st.st?.fetched_at ? store.ago(st.st.fetched_at) : ''}</small>
          </div>
          <input
            type="checkbox"
            class="switch"
            role="switch"
            aria-label={`启用 ${s.name}`}
            checked={s.enabled}
            disabled={store.srcSaving}
            onchange={(e) => onToggleEnabled(e, i)}
          />
          <button
            type="button"
            class="icon-btn edit-btn"
            aria-label={`编辑来源 ${s.name}`}
            onclick={() => store.openSourceDialog(i)}
          >
            <Icon name="edit" size={15} />
          </button>
        </div>
      {:else}
        <p class="empty-msg">没有匹配的来源</p>
      {/each}
    </div>

    <Pagination
      total={matches.length}
      page={current}
      size={store.srcSize}
      sizes={[12, 24, 48]}
      onpage={goPage}
      onsize={setSize}
    />
    <div class="card-foot">抓取失败时会使用上次成功的结果。反代 IP 还需在「参数设置 → 测试选项」中启用。</div>
  </section>

  {#if store.srcSelected.length}
    <div class="batch-bar" role="group" aria-label="批量操作">
      <span id="selected-count" role="status">已选 {store.srcSelected.length} 个</span>
      <button type="button" class="btn sm" disabled={store.srcSaving} onclick={() => store.batchEnabled(true)}>
        批量启用
      </button>
      <button type="button" class="btn sm" disabled={store.srcSaving} onclick={() => store.batchEnabled(false)}>
        批量停用
      </button>
      <button type="button" class="btn sm ghost" onclick={() => store.clearSourceSelection()}>取消选择</button>
    </div>
  {/if}
</div>
