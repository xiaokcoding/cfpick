<script lang="ts">
  import { store } from '../lib/store.svelte';
  import { FIELDS, GROUP_META } from '../lib/format';
  import type { SettingsGroup } from '../lib/types';
  import Icon from './Icon.svelte';

  const groups: { id: SettingsGroup; icon: string }[] = [
    { id: 'out', icon: 'target' },
    { id: 'test', icon: 'gauge' },
    { id: 'score', icon: 'chart' },
    { id: 'repeat', icon: 'refresh' },
  ];
  const meta = $derived(GROUP_META[store.settingsGroup]);
  const defs = $derived(FIELDS[meta.fieldGroup]);

  let lastFocusTick = 0;
  $effect(() => {
    const tick = store.settingsFocusTick;
    if (tick === lastFocusTick) return;
    lastFocusTick = tick;
    const key = store.focusFieldKey;
    if (!key) return;
    requestAnimationFrame(() => {
      const el = document.getElementById('c-' + key) as HTMLElement | null;
      if (!el) return;
      el.focus({ preventScroll: true });
      el.scrollIntoView({ block: 'nearest' });
    });
  });

  async function save() {
    try {
      await store.saveConfig();
    } catch (e) {
      store.toast((e as Error).message);
    }
  }

  function reset() {
    if (!confirm('将所有分组恢复为默认值？域名、手动导入、抓取代理和监听地址将保留。')) return;
    void store.resetConfig();
  }
</script>

<div class="page-settings" id="t-settings">
  <div class="page-head">
    <div>
      <h1 class="serif">参数设置</h1>
      <p title={`数据目录：${store.state?.data_dir ?? ''}`}>数据目录：{store.state?.data_dir}</p>
    </div>
    <div class="page-actions">
      {#if store.unsaved}
        <span class="unsaved" role="status">未保存</span>
      {/if}
      <button type="button" class="btn" onclick={reset}>恢复默认</button>
      <button type="button" class="btn pri" onclick={save}>
        <Icon name="check" size={14} />保存参数
      </button>
    </div>
  </div>

  <div class="settings-layout">
    <nav class="settings-nav" aria-label="参数分组">
      {#each groups as g}
        <button
          type="button"
          aria-pressed={store.settingsGroup === g.id}
          onclick={() => store.setSettingsGroup(g.id, true)}
        >
          <Icon name={g.icon} size={15} />{GROUP_META[g.id].title}
        </button>
      {/each}
    </nav>

    <section class="c-card settings-card">
      <div class="sec-title">
        <h2 class="serif">{meta.title}</h2>
        <p>{meta.desc}</p>
      </div>
      <div class="form-grid">
        {#each defs as def (def.key)}
          {@const id = `c-${def.key}`}
          {@const hintId = `${id}-hint`}
          {#if def.type === 'bool'}
            <div class="field chk-field">
              <label class="check">
                <input
                  id={id}
                  type="checkbox"
                  checked={!!store.draft[def.key]}
                  aria-describedby={def.hint ? hintId : undefined}
                  onchange={(e) => store.setDraft(def.key, e.currentTarget.checked)}
                />
                <span>{def.label}</span>
              </label>
              {#if def.hint}<small id={hintId}>{def.hint}</small>{/if}
            </div>
          {:else if def.type === 'select'}
            <div class="field">
              <label for={id}>{def.label}</label>
              <select
                {id}
                class="input"
                value={String(store.draft[def.key] ?? '')}
                aria-describedby={def.hint ? hintId : undefined}
                onchange={(e) => store.setDraft(def.key, e.currentTarget.value)}
              >
                {#each Object.entries(def.opts ?? {}) as [value, text]}
                  <option {value}>{text}</option>
                {/each}
              </select>
              {#if def.hint}<small id={hintId}>{def.hint}</small>{/if}
            </div>
          {:else if def.type === 'number' || def.type === 'quota'}
            <div class="field">
              <label for={id}>{def.label}</label>
              <input
                {id}
                class="input"
                type="number"
                min={def.type === 'quota' ? -1 : 0}
                step={def.step ?? 1}
                value={String(store.draft[def.key] ?? '')}
                aria-describedby={def.hint ? hintId : undefined}
                oninput={(e) => store.setDraft(def.key, e.currentTarget.value)}
              />
              {#if def.hint}<small id={hintId}>{def.hint}</small>{/if}
            </div>
          {:else}
            <div class="field">
              <label for={id}>{def.label}</label>
              <input
                {id}
                class="input"
                type="text"
                spellcheck="false"
                value={String(store.draft[def.key] ?? '')}
                aria-describedby={def.hint ? hintId : undefined}
                oninput={(e) => store.setDraft(def.key, e.currentTarget.value)}
              />
              {#if def.hint}<small id={hintId}>{def.hint}</small>{/if}
            </div>
          {/if}
        {/each}
      </div>
    </section>
  </div>
</div>
