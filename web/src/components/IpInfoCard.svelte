<script module lang="ts">
  let cardNonce = 0;
</script>

<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let nonce = $state(cardNonce);
  let status = $state<'loading' | 'loaded' | 'error'>('loading');
  let imgEl = $state<HTMLImageElement | null>(null);

  const cardUrl = $derived(nonce ? `https://my.ippure.com/v1/card?t=${nonce}` : 'https://my.ippure.com/v1/card');
  const net = $derived(store.state?.result?.network ?? null);

  $effect(() => {
    cardUrl;
    if (imgEl && imgEl.complete && imgEl.naturalWidth > 0) {
      status = 'loaded';
    }
  });

  function refresh() {
    status = 'loading';
    cardNonce = Date.now();
    nonce = cardNonce;
  }
</script>

<section class="c-card ip-info-card" aria-label="当前 IP 信息">
  <div class="card-head">
    <h2>当前 IP 信息</h2>
    <button
      type="button"
      class="icon-btn sm"
      title="刷新 IP 信息卡片"
      aria-label="刷新 IP 信息卡片"
      onclick={refresh}
    >
      <Icon name="refresh" size={14} />
    </button>
  </div>

  {#if status !== 'error'}
    <a
      class="ippure-link"
      href="https://ippure.com"
      target="_blank"
      rel="noopener noreferrer"
      title="点击前往 IPPure 查看完整 IP 纯净度与风险详情"
    >
      {#if status === 'loading'}
        <div class="ippure-skeleton" aria-hidden="true">
          <span>正在加载 IPPure 信息卡片…</span>
        </div>
      {/if}
      <img
        bind:this={imgEl}
        class="ippure-img"
        class:loaded={status === 'loaded'}
        src={cardUrl}
        alt="访客 IP 信息卡片"
        referrerpolicy="no-referrer"
        onload={() => (status = 'loaded')}
        onerror={() => (status = 'error')}
      />
    </a>
  {:else}
    <div class="ippure-fallback">
      <div class="ippure-fallback-head">
        <Icon name="globe" size={15} />
        <span>IPPure 卡片加载失败</span>
      </div>
      {#if net && (net.ip || net.name)}
        <dl class="ippure-local">
          {#if net.ip}
            <div><dt>上次测速出口</dt><dd class="mono">{net.ip}</dd></div>
          {/if}
          {#if net.name}
            <div><dt>运营商</dt><dd>{net.name}</dd></div>
          {/if}
          {#if net.location}
            <div><dt>归属地</dt><dd>{net.location}</dd></div>
          {/if}
        </dl>
      {:else}
        <p class="ippure-fallback-msg">无法连接到 my.ippure.com，请检查网络或代理设置。</p>
      {/if}
      <div class="ippure-fallback-actions">
        <button type="button" class="btn sm" onclick={refresh}>重新加载</button>
        <a class="btn sm ghost" href="https://ippure.com" target="_blank" rel="noopener noreferrer">
          打开 IPPure ↗
        </a>
      </div>
    </div>
  {/if}

  <div class="ip-card-foot">
    <span>数据来源 <a href="https://ippure.com" target="_blank" rel="noopener noreferrer">IPPure</a></span>
    <span title="卡片由浏览器直接加载，若开启系统代理则反映浏览器出口">浏览器当前出口</span>
  </div>
</section>
