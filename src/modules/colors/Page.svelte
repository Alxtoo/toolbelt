<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';

  let colors = $state<string[]>([]);
  let copied = $state('');
  let error = $state('');

  const load = async () => (colors = await invoke<string[]>('color_list'));

  onMount(() => {
    load();
    const un = listen('colors-changed', load);
    return () => un.then((f) => f());
  });

  async function copy(hex: string, rgb: boolean) {
    try {
      await invoke('color_copy', { hex, rgb });
      const key = hex + rgb;
      copied = key;
      setTimeout(() => copied === key && (copied = ''), 1200);
    } catch (err) {
      error = String(err);
    }
  }
</script>

<div class="page">
  <div class="bar">
    <button class="primary" onclick={() => invoke('color_start')}><Icon name="pipette" /> Pick a color</button>
  </div>
  {#if error}<div class="error">{error}</div>{/if}
  <h3>
    <span class="grow">History</span>
    {#if colors.length}<button class="clear" onclick={() => invoke('color_clear')}>Clear</button>{/if}
  </h3>
  <div class="grid">
    {#each colors as c (c)}
      <div class="item">
        <button class="swatch" style:background={c} title="Copy {c}" aria-label="Copy {c}" onclick={() => copy(c, false)}></button>
        <div class="meta">
          <span class="hex">{copied === c + false ? 'Copied' : c}</span>
          <button class="rgb" title="Copy as rgb()" onclick={() => copy(c, true)}>{copied === c + true ? 'Copied' : 'rgb'}</button>
        </div>
      </div>
    {:else}
      <div class="empty muted">No colors yet. Pick one, or press the color hotkey (see Settings).</div>
    {/each}
  </div>
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 4px; max-width: 720px; }
  .bar { display: flex; gap: 8px; }
  .primary { display: flex; align-items: center; gap: 6px; background: var(--card-sel); padding: 6px 14px; border: 1px solid var(--border); }
  .error { color: var(--red); font-size: 12px; padding: 4px 2px 0; }
  h3 { display: flex; align-items: center; margin: 14px 0 6px; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .grow { flex: 1; }
  .clear { font-size: 11px; letter-spacing: 0; text-transform: none; color: var(--muted); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(96px, 1fr)); gap: 10px; }
  .item { background: var(--card); border-radius: 9px; padding: 6px; display: flex; flex-direction: column; gap: 6px; }
  .swatch { height: 52px; border-radius: 6px; border: 1px solid var(--border); padding: 0; }
  .swatch:hover { outline: 2px solid var(--focus); outline-offset: 1px; }
  .meta { display: flex; align-items: center; justify-content: space-between; padding: 0 2px; }
  .hex { font: 12px 'Cascadia Mono', Consolas, monospace; }
  .rgb { font-size: 11px; color: var(--muted); padding: 1px 5px; }
  .rgb:hover { color: var(--text); }
  .empty { grid-column: 1 / -1; padding: 10px 2px; }
</style>
