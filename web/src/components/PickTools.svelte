<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { exportUrl } from '../lib/api';
  import { copyText } from '../lib/clipboard';
  import Icon from './Icon.svelte';

  const lines = $derived(store.pickedView().lines);
  let savingMetrics = $state(false);

  const sortOptions = [
    { key: 'latency_ms', label: '延迟' },
    { key: 'jitter_ms', label: '抖动' },
    { key: 'speed_mbps', label: '速度' },
    { key: 'score', label: '评分' },
  ];
  const sortValue = $derived(
    store.pickSort.key ? `${store.pickSort.key}:${store.pickSort.dir}` : '',
  );

  async function onMetrics(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const checked = input.checked;
    savingMetrics = true;
    try {
      await store.saveLabelMetrics(checked);
    } finally {
      savingMetrics = false;
      if ((store.state?.config.label_metrics ?? false) !== checked) {
        input.checked = store.state?.config.label_metrics ?? false;
      }
    }
  }

  function onSortSelect(e: Event) {
    const value = (e.currentTarget as HTMLSelectElement).value;
    if (!value) return;
    const [key, dir] = value.split(':');
    store.setPickSort(key, Number(dir));
  }

  async function copyAll() {
    const text = lines.join('\n');
    if (!text) {
      store.toast('列表是空的');
      return;
    }
    await copyText(text);
    store.toast('已复制 ' + lines.length + ' 条');
  }
</script>

<div class="results-tools">
  <label class="check" title="复制出来的每一行标注后面带上延迟和速度，如 #HK 45ms 12.3MB/s">
    <input
      type="checkbox"
      checked={store.state?.config.label_metrics ?? false}
      disabled={savingMetrics}
      onchange={onMetrics}
    />
    <span>标注带延迟 / 速度</span>
  </label>
  <select
    class="input select mobile-sort"
    aria-label="优选排序"
    value={sortValue}
    onchange={onSortSelect}
  >
    <option value="" disabled>排序</option>
    {#each sortOptions as opt}
      <option value="{opt.key}:1">{opt.label} ↑</option>
      <option value="{opt.key}:-1">{opt.label} ↓</option>
    {/each}
  </select>
  <div class="seg seg-sm" role="group" aria-label="显示方式">
    <button type="button" aria-pressed={!store.showText} onclick={() => (store.showText = false)}>表格</button>
    <button type="button" aria-pressed={store.showText} onclick={() => (store.showText = true)}>文本</button>
  </div>
  <a class="btn sm" href={exportUrl('txt', false, store.viewNet, store.viewRun)} download>
    <Icon name="download" size={14} />TXT
  </a>
  <a
    class="btn sm"
    href={exportUrl('csv', true, store.viewNet, store.viewRun)}
    title="导出全部结果，含未入选地址"
    download
  >
    <Icon name="download" size={14} />CSV
  </a>
  <button type="button" class="btn sm pri copy-btn" disabled={!lines.length} onclick={copyAll}>
    <Icon name="copy" size={14} />
    <span>复制全部 {lines.length} 条</span>
  </button>
</div>
