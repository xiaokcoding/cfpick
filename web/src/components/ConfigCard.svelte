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

  const result = $derived(store.state?.result ?? null);
  const ports = $derived(store.state?.config.ports ?? []);
  const portsLabel = $derived(ports.length === 1 ? String(ports[0]) : `${ports.length} 个`);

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
      class="input"
      value={String(store.draft.domain ?? '')}
      placeholder="speed.cloudflare.com"
      spellcheck="false"
      autocapitalize="none"
      autocomplete="off"
      aria-describedby="domain-help"
      disabled={store.running || store.starting}
      oninput={(e) => store.setDraft('domain', e.currentTarget.value)}
      onchange={() => store.queueDomainSave()}
    />
    {#if helpOpen}
      <div id="domain-help" class="domain-help">
        建议填写自己的验证域名。留空将使用 speed.cloudflare.com 验证，结果可能不适用于你的域名。
      </div>
    {/if}
  </div>

  <fieldset class="field mode-field" disabled={store.running || store.starting}>
    <legend>测试模式</legend>
    <div class="radios">
      {#each modes as mode}
        <label class="radio">
          <input
            type="radio"
            name="mode"
            value={mode.id}
            checked={store.modeChoice === mode.id}
            onchange={() => store.setMode(mode.id)}
          />
          <span>{mode.label}</span>
        </label>
      {/each}
    </div>
    <p class="mode-note" id="mode-hint">{store.modeHint}</p>
  </fieldset>

  <div class="config-links">
    <button type="button" class="meta-link" onclick={() => store.showPage('sources')}>
      <span>已启用来源</span><b>{store.enabledSourceCount} 个</b><em>›</em>
    </button>
    <button
      type="button"
      class="meta-link"
      title={ports.join(', ')}
      onclick={() => store.openSettings('test', 'ports')}
    >
      <span>测试端口</span><b>{portsLabel}</b><em>›</em>
    </button>
    <button
      type="button"
      class="meta-link"
      onclick={() => store.openSettings('out', 'total')}
    >
      <span>输出目标</span><b>{store.state?.config.total ?? '—'} 条</b><em>›</em>
    </button>
  </div>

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
</section>
