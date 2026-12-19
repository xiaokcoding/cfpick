<script lang="ts">
  import brandSvg from '../../../assets/cfpick.svg?raw';
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  const brandIconUrl = `data:image/svg+xml,${encodeURIComponent(brandSvg.replace(/\s+/g, ' ').trim())}`;

  let theme = $state<'light' | 'dark'>(
    document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light',
  );

  const items: { id: 'result' | 'sources' | 'settings' | 'history'; label: string; icon: string }[] = [
    { id: 'result', label: '优选测试', icon: 'pulse' },
    { id: 'sources', label: '来源管理', icon: 'stack' },
    { id: 'settings', label: '参数设置', icon: 'sliders' },
    { id: 'history', label: '历史记录', icon: 'history' },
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
      <img class="brand-mark" src={brandIconUrl} width="30" height="30" alt="" aria-hidden="true" />
      <span class="brand-name">cfpick</span>
      {#if store.state?.version}
        <small class="brand-ver">v{store.state.version}</small>
      {/if}
    </div>
    <nav class="main-nav" aria-label="主导航">
      {#each items as item}
        <button
          type="button"
          aria-pressed={store.page === item.id}
          aria-current={store.page === item.id ? 'page' : undefined}
          onclick={() => store.showPage(item.id)}
        >
          <Icon name={item.icon} size={15} />
          <span>{item.label}</span>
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
