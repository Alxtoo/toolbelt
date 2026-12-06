<script lang="ts">
  // Overview widget: the last few clips, click to copy.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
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
    const t = setInterval(() => (now = Date.now()), 30_000);
    return () => (un.then((f) => f()), clearInterval(t));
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
    grid-column: 1 / -1; /* full width on the Overview grid */
    position: relative;
    min-width: 0;
    padding: 10px 12px 12px 15px;
    background: var(--card);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .card::before {
    content: '';
    position: absolute;
    left: 0; top: 7px; bottom: 7px;
    width: 3px;
    border-radius: 2px;
    background: var(--grey);
  }
  h3 { margin: 0 0 4px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .item { display: flex; align-items: center; gap: 8px; padding: 6px 10px; background: var(--card-sel); border-radius: 7px; text-align: left; min-width: 0; }
  .item:hover { filter: brightness(1.2); }
  .glyph { color: var(--muted); display: flex; }
  .text { flex: 1; min-width: 0; }
  .meta { color: var(--muted); font-size: 11px; white-space: nowrap; }
  .none { padding: 2px 0 4px; }
</style>
