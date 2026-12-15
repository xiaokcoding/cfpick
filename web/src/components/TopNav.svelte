<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let theme = $state<'light' | 'dark'>(
    document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light',
  );

  const items: { id: 'result' | 'sources' | 'settings' | 'history'; label: string }[] = [
    { id: 'result', label: '优选测试' },
    { id: 'sources', label: '来源管理' },
    { id: 'settings', label: '参数设置' },
    { id: 'history', label: '历史记录' },
  ];

  function toggleTheme() {
    const next = theme === 'dark' ? 'light' : 'dark';
    theme = next;
    document.documentElement.dataset.theme = next;
    localStorage.setItem('cfpick-theme', next);
  }
</script>

<header class="site-head">
  <div class="head-inner">
    <div class="brand">
      <svg class="brand-mark" width="28" height="28" viewBox="0 0 32 32" aria-hidden="true">
        <rect width="32" height="32" rx="7" fill="var(--accent)" />
        <path
          d="M6.5 16.5h4.2l2.3-5.6 3.6 10.4 2.4-5.8h6.5"
          fill="none"
          stroke="var(--accent-ink)"
          stroke-width="2.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <span class="brand-name">cfpick</span>
      {#if store.state?.version}
        <small class="brand-ver">v{store.state.version}</small>
      {/if}
    </div>
    <nav class="main-nav" aria-label="主导航">
      {#each items as item, i}
        <button
          type="button"
          aria-pressed={store.page === item.id}
          aria-current={store.page === item.id ? 'page' : undefined}
          onclick={() => store.showPage(item.id)}
        >
          <small>0{i + 1}</small>{item.label}
        </button>
      {/each}
    </nav>
    <div class="head-tools">
      <button
        type="button"
        class="btn ghost head-update"
        onclick={() => store.checkUpdate()}
        disabled={store.updateBusy}
        title="检查更新，GitHub 连接失败时自动尝试备用镜像"
      >
        <Icon name="refresh" />
        <span>{store.updateLabel}</span>
      </button>
      <button
        type="button"
        class="icon-btn"
        onclick={toggleTheme}
        aria-label={theme === 'dark' ? '切换浅色模式' : '切换深色模式'}
        title={theme === 'dark' ? '切换浅色模式' : '切换深色模式'}
        aria-pressed={theme === 'dark'}
      >
        <Icon name={theme === 'dark' ? 'sun' : 'moon'} />
      </button>
    </div>
  </div>
</header>
