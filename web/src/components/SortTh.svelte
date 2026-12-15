<script lang="ts">
  let {
    label,
    sortKey,
    sort,
    onsort,
    cls = '',
    title = '',
  }: {
    label: string;
    sortKey: string;
    sort: { key: string; dir: number };
    onsort: (key: string) => void;
    cls?: string;
    title?: string;
  } = $props();

  const active = $derived(sort.key === sortKey);
  const ariaSort = $derived(active ? (sort.dir === 1 ? 'ascending' : 'descending') : 'none');
</script>

<th class={cls} aria-sort={ariaSort} {title}>
  <button type="button" class="sort-btn" class:active onclick={() => onsort(sortKey)}>
    {label}<span class="sort-ind" aria-hidden="true">{active ? (sort.dir > 0 ? '↑' : '↓') : '↕'}</span>
  </button>
</th>
