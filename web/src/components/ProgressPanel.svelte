<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let open = $state(true);
  let logEl = $state<HTMLDivElement | null>(null);
  let prevRunning = false;

  $effect(() => {
    const running = store.running;
    if (running) open = true;
    else if (prevRunning) open = false;
    prevRunning = running;
  });

  $effect(() => {
    if (store.logs.length && logEl) logEl.scrollTop = logEl.scrollHeight;
  });
</script>

<details class="c-card progress-card" bind:open>
  <summary>
    <span class="progress-title">
      <Icon name={store.running ? 'pulse' : store.progressTitle === '测试完成' ? 'check' : 'info'} size={15} />
      <b>{store.progressTitle}</b>
    </span>
    <span class="progress-net">{store.runNet}</span>
  </summary>
  <div class="progress-body">
    {#if store.stages.length}
      <div class="stage-list">
        {#each store.stages as stage (stage.key)}
          <div class="stage-row">
            <span class="stage-name">{stage.name}</span>
            <span class="stage-bar" class:done={stage.finished}>
              <i style="transform:scaleX({Math.min(1, stage.total ? stage.done / stage.total : 0)})"></i>
            </span>
            <span class="stage-num">{stage.done}/{stage.total}，通过 {stage.passed}</span>
          </div>
        {/each}
      </div>
    {/if}
    <details class="log-details" bind:open={store.logOpen}>
      <summary>运行日志</summary>
      <div id="log" class="log" role="log" bind:this={logEl}>
        {#each store.logs as line}
          <div class:warning={line.level === 'warn'}>{line.level === 'warn' ? '⚠ ' : ''}{line.msg}</div>
        {:else}
          <div class="muted">暂无日志</div>
        {/each}
      </div>
    </details>
  </div>
</details>
