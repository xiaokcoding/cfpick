<script lang="ts">
  let {
    total,
    page,
    size,
    sizes,
    onpage,
    onsize,
    label = '条',
  }: {
    total: number;
    page: number;
    size: number;
    sizes: number[];
    onpage: (page: number) => void;
    onsize: (size: number) => void;
    label?: string;
  } = $props();

  const pages = $derived(Math.max(1, Math.ceil(total / size)));
  const current = $derived(Math.min(Math.max(1, page), pages));
  const start = $derived((current - 1) * size);
  const links = $derived.by(() => {
    const numbers = new Set([1, current - 1, current, current + 1, pages]);
    const out: (number | '…')[] = [];
    let last = 0;
    for (const n of [...numbers].sort((a, b) => a - b)) {
      if (n < 1 || n > pages) continue;
      if (last && n > last + 1) out.push('…');
      out.push(n);
      last = n;
    }
    return out;
  });
</script>

{#if total > sizes[0]}
  <div class="pager" role="navigation" aria-label="分页">
    <span role="status">第 {start + 1}–{Math.min(start + size, total)} 条，共 {total} {label}</span>
    <select
      class="input pager-size"
      aria-label="每页条数"
      value={String(size)}
      onchange={(e) => onsize(Number(e.currentTarget.value))}
    >
      {#each sizes as n}
        <option value={String(n)}>{n} 条 / 页</option>
      {/each}
    </select>
    <div class="pager-buttons">
      <button type="button" class="btn sm" disabled={current <= 1} onclick={() => onpage(current - 1)}>
        上一页
      </button>
      {#each links as link}
        {#if link === '…'}
          <span class="pager-gap" aria-hidden="true">…</span>
        {:else}
          <button
            type="button"
            class="btn sm pager-num"
            aria-current={link === current ? 'page' : undefined}
            onclick={() => onpage(link)}
          >
            {link}
          </button>
        {/if}
      {/each}
      <button type="button" class="btn sm" disabled={current >= pages} onclick={() => onpage(current + 1)}>
        下一页
      </button>
    </div>
  </div>
{/if}
