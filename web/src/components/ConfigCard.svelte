<script lang="ts">
  import { store } from '../lib/store.svelte';
  import type { ModeChoice } from '../lib/types';
  import Icon from './Icon.svelte';

  let helpOpen = $state(false);
  let fieldWrap = $state<HTMLElement | null>(null);

  const modes: { id: ModeChoice; label: string }[] = [
    { id: 'auto', label: '自动' },
    { id: 'quick', label: '日常复测' },
    { id: 'full', label: '全量扫描' },
  ];

  const busy = $derived(store.running || store.starting);
  const result = $derived(store.state?.result ?? null);
  const cfg = $derived(store.state?.config ?? null);
  const ports = $derived(cfg?.ports ?? []);
  const portsLabel = $derived(ports.length === 1 ? String(ports[0]) : `${ports.length} 个`);
  const regionsLabel = $derived(
    cfg?.regions?.length
      ? cfg.regions.slice(0, 3).join(', ') + (cfg.regions.length > 3 ? ` +${cfg.regions.length - 3}` : '')
      : '不限',
  );

  const links = $derived([
    { label: '已启用来源', value: `${store.enabledSourceCount} 个`, onclick: () => store.showPage('sources') },
    { label: '测试端口', value: portsLabel, title: ports.join(', '), onclick: () => store.openSettings('test', 'ports') },
    { label: '输出目标', value: `${cfg?.total ?? '—'} 条`, onclick: () => store.openSettings('out', 'total') },
    { label: '延迟上限', value: `${cfg?.max_latency_ms ?? '—'} ms`, onclick: () => store.openSettings('test', 'max_latency_ms') },
    { label: '速度下限', value: `${cfg?.min_speed_mbps ?? '—'} MB/s`, onclick: () => store.openSettings('test', 'min_speed_mbps') },
    { label: '指定地区', value: regionsLabel, onclick: () => store.openSettings('test', 'regions') },
  ]);

  function onWindowClick(e: MouseEvent) {
    if (!helpOpen) return;
    if (fieldWrap && !fieldWrap.contains(e.target as Node)) helpOpen = false;
  }
</script>

<svelte:window onclick={onWindowClick} onkeydown={(e) => e.key === 'Escape' && (helpOpen = false)} />

<section class="c-card config-card">
  <div class="card-head">
    <h2 class="serif">测试配置</h2>
    <span>{result ? '本次' : '新测试'}</span>
  </div>

  <div class="config-fields-row">
    <div class="field domain-field" bind:this={fieldWrap}>
      <div class="label-row">
        <label for="domain">验证域名</label>
        <button
          type="button"
          class="help-btn"
          aria-expanded={helpOpen}
          aria-controls="domain-help"
          aria-label="验证域名说明"
          onclick={() => (helpOpen = !helpOpen)}
        >
          <Icon name="info" size={14} />
        </button>
      </div>
      <input
        id="domain"
        class="input mono"
        value={String(store.draft.domain ?? '')}
        placeholder="speed.cloudflare.com"
        spellcheck="false"
        autocapitalize="none"
        autocomplete="off"
        aria-describedby="domain-help"
        disabled={busy}
        oninput={(e) => store.setDraft('domain', e.currentTarget.value)}
        onchange={() => store.queueDomainSave()}
      />
      {#if helpOpen}
        <div id="domain-help" class="domain-help">
          建议填写自己的验证域名。留空将使用 speed.cloudflare.com 验证，结果可能不适用于你的域名。
        </div>
      {/if}
    </div>

    <fieldset class="field mode-field" disabled={busy}>
      <legend>测试模式</legend>
      <div class="seg mode-seg" role="group" aria-label="测试模式">
        {#each modes as mode}
          <button
            type="button"
            aria-pressed={store.modeChoice === mode.id}
            onclick={() => store.setMode(mode.id)}
          >
            {mode.label}
          </button>
        {/each}
      </div>
      <p class="mode-note" id="mode-hint">{store.modeHint}</p>
    </fieldset>
  </div>

  <div class="config-links">
    {#each links as item}
      <button type="button" class="meta-link" title={item.title} onclick={item.onclick}>
        <span>{item.label}</span><b>{item.value}</b><em>›</em>
      </button>
    {/each}
  </div>

  <div class="config-foot">
    {#if result}
      <div class="side-meta">
        <span class="meta-dot"></span>{store.netInfo}
        <small>{store.resultMeta}</small>
      </div>
    {:else}
      <div class="side-meta">
        <span class="meta-dot empty"></span>本地网络 · 尚未测试
        <small>填写验证域名后开始第一次测试。</small>
      </div>
    {/if}

    {#if store.running}
      <button type="button" class="btn danger run-btn" onclick={() => store.cancelRun()}>
        <Icon name="stop" />
        <span>取消测试</span>
      </button>
    {:else}
      <button
        type="button"
        class="btn pri run-btn"
        disabled={store.starting}
        onclick={() => store.startRun()}
      >
        <Icon name={result ? 'refresh' : 'play'} />
        <span>{store.starting ? '准备中…' : result ? '重新测试' : '开始测试'}</span>
      </button>
    {/if}
  </div>
</section>
