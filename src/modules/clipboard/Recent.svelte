<script lang="ts">
  // Overview widget: the last few clips, click to copy.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import { kindLabel, title, type Clip } from './types';

  let clips = $state<Clip[]>([]);
  let now = $state(Date.now());
  let copied = $state<number | null>(null);

  async function load() {
    clips = (await invoke<Clip[]>('clip_list', { query: '', filter: 'recent' })).slice(0, 5);
    now = Date.now();
  }

  onMount(() => {
    load();
    const un = listen('clips-changed', load);
    const stop = ticker(() => (now = Date.now()), 30_000); // relative times, only while shown
    return () => (un.then((f) => f()), stop());
  });

  async function copy(c: Clip) {
    await invoke('clip_copy', { id: c.id });
    copied = c.id;
    setTimeout(() => copied === c.id && (copied = null), 1200);
  }
</script>

<div class="card">
  <h3>Recent clips</h3>
  {#each clips as c (c.id)}
    <button class="item" title="Click to copy" onclick={() => copy(c)}>
      <span class="glyph"><Icon name={c.kind} /></span>
      <span class="text ellipsis">{title(c) || '(empty)'}</span>
      <span class="meta">{copied === c.id ? 'Copied' : `${kindLabel[c.kind]} · ${relTime(c.created_at, now)}`}</span>
    </button>
  {:else}
    <div class="muted none">Copy something to start</div>
  {/each}
</div>

<style>
  .card {
    min-width: 0;
    padding: 10px 12px 12px;
    background: var(--card);
    box-shadow: inset 0 0 0 1px var(--edge);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  h3 { margin: 0 0 4px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .item { display: flex; align-items: center; gap: 8px; padding: 6px 10px; background: var(--card-sel); border-radius: 7px; text-align: left; min-width: 0; }
  .item:hover { filter: brightness(1.2); }
  .glyph { color: var(--muted); display: flex; }
  .text { flex: 1; min-width: 0; }
  .meta { color: var(--muted); font-size: 11px; white-space: nowrap; }
  .none { padding: 2px 0 4px; }
</style>
