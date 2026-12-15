<script lang="ts">
  import { store } from '../lib/store.svelte';
  let dlg = $state<HTMLDialogElement | null>(null);

  $effect(() => {
    if (store.sourceDialog.open && dlg && !dlg.open) dlg.showModal();
  });

  function onCancel(e: Event) {
    e.preventDefault();
    store.closeSourceDialog();
  }
</script>

{#if store.sourceDialog.open}
  <dialog
    class="sheet-dialog"
    bind:this={dlg}
    aria-labelledby="dlg-title"
    oncancel={onCancel}
    onclick={(e) => {
      if (e.target === dlg) store.closeSourceDialog();
    }}
  >
    <div class="dialog-inner">
      {#if store.sourceDialog.error}
        <div class="err" role="alert">{store.sourceDialog.error}</div>
      {/if}
      <h3 id="dlg-title" class="serif">{store.sourceDialog.editIdx >= 0 ? '编辑来源' : '添加来源'}</h3>
      <div class="form-grid">
        <div class="field">
          <label for="s-name">名称</label>
          <input id="s-name" class="input" bind:value={store.sourceDialog.name} disabled={store.srcSaving} />
        </div>
        <div class="field">
          <label for="s-cat">类别</label>
          <select id="s-cat" class="input" bind:value={store.sourceDialog.category} disabled={store.srcSaving}>
            <option value="third">第三方优选</option>
            <option value="proxy">反代IP</option>
            <option value="domain">优选域名</option>
            <option value="official">官方段</option>
          </select>
        </div>
        <div class="field span-2">
          <label for="s-url">网址</label>
          <input
            id="s-url"
            class="input"
            placeholder="https://…"
            spellcheck="false"
            bind:value={store.sourceDialog.url}
            disabled={store.srcSaving}
          />
        </div>
        <div class="field span-2">
          <label for="s-items">或直接填内容（每行一个 IP / CIDR / 域名）</label>
          <textarea
            id="s-items"
            class="input"
            rows="8"
            spellcheck="false"
            bind:value={store.sourceDialog.items}
            disabled={store.srcSaving}
          ></textarea>
        </div>
        <div class="field">
          <label for="s-label">标注（域名来源用）</label>
          <input
            id="s-label"
            class="input"
            placeholder="如 乌克兰官方"
            bind:value={store.sourceDialog.label}
            disabled={store.srcSaving}
          />
        </div>
        <div class="field">
          <label for="s-ttl">缓存有效期（小时）</label>
          <input
            id="s-ttl"
            class="input"
            type="number"
            min="0"
            step="0.5"
            bind:value={store.sourceDialog.ttl}
            disabled={store.srcSaving}
          />
        </div>
        <div class="field chk-field">
          <label class="check">
            <input type="checkbox" bind:checked={store.sourceDialog.ipv6} disabled={store.srcSaving} />
            <span>这是 IPv6 来源</span>
          </label>
        </div>
      </div>
      <div class="dialog-actions">
        {#if store.sourceDialog.editIdx >= 0}
          <button
            type="button"
            class="btn danger dialog-delete"
            disabled={store.srcSaving}
            onclick={() => store.deleteSourceDialog()}>删除来源</button
          >
        {/if}
        <button type="button" class="btn" disabled={store.srcSaving} onclick={() => store.closeSourceDialog()}>
          取消
        </button>
        <button type="button" class="btn pri" disabled={store.srcSaving} onclick={() => store.saveSourceDialog()}>
          保存
        </button>
      </div>
    </div>
  </dialog>
{/if}
