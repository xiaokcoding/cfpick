<script lang="ts">
  import { store } from '../lib/store.svelte';
  let dlg = $state<HTMLDialogElement | null>(null);

  $effect(() => {
    if (store.importDialog.open && dlg && !dlg.open) dlg.showModal();
  });

  function onCancel(e: Event) {
    e.preventDefault();
    store.closeImportDialog();
  }
</script>

{#if store.importDialog.open}
  <dialog
    class="narrow-dialog"
    bind:this={dlg}
    aria-labelledby="import-title"
    oncancel={onCancel}
    onclick={(e) => {
      if (e.target === dlg) store.closeImportDialog();
    }}
  >
    <div class="dialog-inner">
      {#if store.importDialog.error}
        <div class="err" role="alert">{store.importDialog.error}</div>
      {/if}
      <h3 id="import-title" class="serif"><label for="manual">手动导入</label></h3>
      <p class="dialog-desc">每行一个 IP、CIDR 或域名，会和其他来源一起参加测试。</p>
      <textarea
        id="manual"
        class="input manual-text"
        rows="8"
        spellcheck="false"
        placeholder="104.16.1.2&#10;172.64.0.0/24&#10;example.com"
        value={String(store.draft.manual ?? '')}
        oninput={(e) => store.setDraft('manual', e.currentTarget.value)}
      ></textarea>
      <div class="dialog-actions">
        <button type="button" class="btn" onclick={() => store.closeImportDialog()}>关闭</button>
        <button type="button" class="btn pri" onclick={() => store.saveImportDialog()}>保存</button>
      </div>
    </div>
  </dialog>
{/if}
