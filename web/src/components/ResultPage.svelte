<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Alerts from './Alerts.svelte';
  import AllPanel from './AllPanel.svelte';
  import AllTools from './AllTools.svelte';
  import ConfigCard from './ConfigCard.svelte';
  import FirstRun from './FirstRun.svelte';
  import Icon from './Icon.svelte';
  import MapCard from './MapCard.svelte';
  import MapDialog from './MapDialog.svelte';
  import PickPanel from './PickPanel.svelte';
  import PickTools from './PickTools.svelte';
  import ProgressPanel from './ProgressPanel.svelte';
  import ResultBand from './ResultBand.svelte';

  const result = $derived(store.state?.result ?? null);
  const pickedView = $derived(store.pickedView());
  const pickedCount = $derived(pickedView.rows.length);
  const allCount = $derived(result?.rows.length ?? 0);
  const pickTitleMeta = $derived(
    result
      ? `${pickedCount} 条 · ${store.ago(result.started)} · ${result.mode === 'full' ? '全量扫描' : '日常复测'}`
      : '',
  );

  function fullTime(ts: number): string {
    return new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false });
  }
</script>

<div class="result-page" class:has-result={!!result}>
  <div class="masthead">
    <div class="masthead-main">
      <h1 class="serif">Cloudflare 网络优选</h1>
      <p>在本机测试 Cloudflare IP 和域名，按当前网络下的表现生成优选列表。</p>
    </div>
    <div class="mastmeta">
      {#if result}
        <b>{store.netInfo}</b>
        <span>{store.resultMeta}</span>
      {:else}
        <b>尚未测试</b>
        <span>填写验证域名，开始第一次测试</span>
      {/if}
    </div>
  </div>

  {#if store.viewRun != null && result}
    <div class="history-view-banner">
      <span>
        正在查看历史结果 · {store.ago(result.started)}（{fullTime(result.started)}） · {result.mode === 'full'
          ? '全量扫描'
          : '日常复测'}
      </span>
      <button type="button" class="btn sm" onclick={() => store.viewNetwork(result.network.id)}>
        返回最新结果
      </button>
    </div>
  {/if}

  <Alerts />
  <ResultBand />

  <div class="result-cols">
    <aside class="col-left">
      <ConfigCard />
    </aside>

    <main class="col-main">
      {#if store.progressVisible}
        <ProgressPanel />
      {/if}

      {#if result}
        <MapCard />
        <section class="c-results" id="results-card">
          <div class="results-head">
            <div class="results-title">
              <h2 class="serif">{store.tab === 'pick' ? '优选列表' : '全部结果'}</h2>
              <span>{store.tab === 'pick' ? pickTitleMeta : `${allCount} 条 · 含未入选地址`}</span>
            </div>
            <nav class="c-tabs" aria-label="结果视图">
              <button
                type="button"
                class="tab"
                aria-pressed={store.tab === 'pick'}
                onclick={() => (store.tab = 'pick')}
              >
                优选列表 <b>{pickedCount}</b>
              </button>
              <button
                type="button"
                class="tab"
                aria-pressed={store.tab === 'all'}
                onclick={() => (store.tab = 'all')}
              >
                全部结果 <b>{allCount}</b>
              </button>
            </nav>
            {#if store.tab === 'pick'}
              <PickTools />
            {:else}
              <AllTools />
            {/if}
          </div>
          {#if store.tab === 'pick'}
            <PickPanel />
          {:else}
            <AllPanel />
          {/if}
        </section>
      {:else if !store.running}
        <FirstRun />
      {:else}
        <section class="c-card running-wait">
          <Icon name="pulse" size={18} />
          <p>正在收集候选并逐个验证，完成后结果会出现在这里。</p>
        </section>
      {/if}
    </main>
  </div>

  <MapDialog />
</div>
