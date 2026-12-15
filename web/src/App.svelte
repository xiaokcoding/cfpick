<script lang="ts">
  import { onMount } from 'svelte';
  import { store } from './lib/store.svelte';
  import Icon from './components/Icon.svelte';
  import TopNav from './components/TopNav.svelte';
  import ResultPage from './components/ResultPage.svelte';
  import SourcesPage from './components/SourcesPage.svelte';
  import SettingsPage from './components/SettingsPage.svelte';
  import HistoryPage from './components/HistoryPage.svelte';
  import Toast from './components/Toast.svelte';
  import SourceDialog from './components/SourceDialog.svelte';
  import ImportDialog from './components/ImportDialog.svelte';

  onMount(() => {
    void store.init();
    const onKey = () => document.documentElement.setAttribute('data-keyboard', '');
    const onPointer = () => document.documentElement.removeAttribute('data-keyboard');
    window.addEventListener('keydown', onKey, true);
    window.addEventListener('pointerdown', onPointer, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      window.removeEventListener('pointerdown', onPointer, true);
    };
  });
</script>

<svg class="symbols" aria-hidden="true" xmlns="http://www.w3.org/2000/svg">
  <symbol id="i-pulse" viewBox="0 0 24 24"><path d="M2 12h5l3-9 4 18 3-9h5" /></symbol>
  <symbol id="i-stack" viewBox="0 0 24 24">
    <path d="M2 7l10-5 10 5-10 5z M2 12l10 5 10-5M2 17l10 5 10-5" />
  </symbol>
  <symbol id="i-sliders" viewBox="0 0 24 24">
    <path
      d="M4 7h5m5 0h6M4 17h8m5 0h3 M14 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0M17 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0"
    />
  </symbol>
  <symbol id="i-history" viewBox="0 0 24 24"><path d="M3 4v5h5M3.5 9a9 9 0 1 1 0 6M12 7v5l3 2" /></symbol>
  <symbol id="i-moon" viewBox="0 0 24 24"><path d="M20.9 13a9 9 0 1 1-10-10 7.3 7.3 0 0 0 10 10Z" /></symbol>
  <symbol id="i-sun" viewBox="0 0 24 24">
    <path
      d="M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 1v2m0 18v2M1 12h2m18 0h2M4 4l1.5 1.5M18.5 18.5L20 20M4 20l1.5-1.5m13-13L20 4"
    />
  </symbol>
  <symbol id="i-refresh" viewBox="0 0 24 24">
    <path d="M3 4v5h5M3 9a9 9 0 0 1 17-1m1 12v-5h-5m5 0a9 9 0 0 1-17 1" />
  </symbol>
  <symbol id="i-globe" viewBox="0 0 24 24">
    <path d="M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M2 12h20M12 2a16 16 0 0 0 0 20 16 16 0 0 0 0-20" />
  </symbol>
  <symbol id="i-info" viewBox="0 0 24 24">
    <path d="M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M12 16v-5m0-3v-.1" />
  </symbol>
  <symbol id="i-gauge" viewBox="0 0 24 24">
    <path d="M3.5 18a10 10 0 1 1 17 0zM10 15l6-7m-4-3v1M5 12h1m12 0h1" />
  </symbol>
  <symbol id="i-play" viewBox="0 0 24 24"><path d="M6 4q0-2 2-1l13 8q1.5 1 0 2L8 21q-2 1-2-1z" /></symbol>
  <symbol id="i-stop" viewBox="0 0 24 24"><path d="M5 5h14v14H5z" /></symbol>
  <symbol id="i-arrow" viewBox="0 0 24 24"><path d="M4 12h16m-6-6 6 6-6 6" /></symbol>
  <symbol id="i-chart" viewBox="0 0 24 24"><path d="M3 3v16q0 2 2 2h16M8 15v-5m5 5V5m5 10V8" /></symbol>
  <symbol id="i-port" viewBox="0 0 24 24"><path d="M3 4h18v12h-5v4H8v-4H3zM8 8v3m4-3v3m4-3v3" /></symbol>
  <symbol id="i-target" viewBox="0 0 24 24">
    <path d="M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 12v.1" />
  </symbol>
  <symbol id="i-plus" viewBox="0 0 24 24"><path d="M5 12h14M12 5v14" /></symbol>
  <symbol id="i-download" viewBox="0 0 24 24">
    <path d="M12 2v13m-5-5 5 5 5-5M3 15v4q0 2 2 2h14q2 0 2-2v-4" />
  </symbol>
  <symbol id="i-copy" viewBox="0 0 24 24"><path d="M9 9h12v12H9zM5 15H3V3h12v2" /></symbol>
  <symbol id="i-check" viewBox="0 0 24 24"><path d="M4 12l5 5L20 6" /></symbol>
  <symbol id="i-next" viewBox="0 0 24 24"><path d="m9 5 7 7-7 7" /></symbol>
  <symbol id="i-search" viewBox="0 0 24 24"><circle cx="10" cy="10" r="7" /><path d="m15 15 6 6" /></symbol>
  <symbol id="i-panel" viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2.5" /><path d="M10 4v16" /></symbol>
  <symbol id="i-edit" viewBox="0 0 24 24"><path d="m3 21 5-1L21 7l-4-4L4 16zM14 6l4 4" /></symbol>
  <symbol id="i-maximize" viewBox="0 0 24 24">
    <path d="M8 3H3v5M16 3h5v5M8 21H3v-5M21 16v5h-5" />
  </symbol>
  <symbol id="i-close" viewBox="0 0 24 24"><path d="M5 5l14 14M19 5 5 19" /></symbol>
</svg>

<TopNav />

<main class="wrap">
  {#if store.running && store.page !== 'result'}
    <button type="button" class="running-link" onclick={() => store.showProgress()}>
      <Icon name="pulse" size={15} />
      测试正在进行，查看进度
      <Icon name="arrow" size={14} />
    </button>
  {/if}

  {#if store.fatal && !store.ready}
    <div class="alerts">
      <div class="err" role="alert">{store.fatal}</div>
    </div>
    <button type="button" class="btn" onclick={() => void store.init()}>重试</button>
  {:else if !store.ready}
    <div class="loading-state">正在加载…</div>
  {:else if store.page === 'result'}
    <ResultPage />
  {:else if store.page === 'sources'}
    <SourcesPage />
  {:else if store.page === 'settings'}
    <SettingsPage />
  {:else}
    <HistoryPage />
  {/if}
</main>

<Toast />
<SourceDialog />
<ImportDialog />
