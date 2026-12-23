<script lang="ts">
  // Overview widget: the last few clips, click to copy.
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import { generations } from './generation';
  import Thumb from './Thumb.svelte';
  import { kindLabel, title, type Clip } from './types';

  let clips = $state<Clip[]>([]);
  let now = $state(Date.now());
  let copied = $state<number | null>(null);

  const results = generations<Clip[]>((all) => {
    clips = all.slice(0, 5);
    now = Date.now();
  });
  const load = () => results.load(() => invoke<Clip[]>('clip_list', { query: '', filter: 'recent' }), false);

  onMount(() => {
    load();
    const un = listen('clips-changed', load);
    const stop = ticker(() => (now = Date.now()), 30_000); // relative times, only while shown
    return () => (un.then((f) => f()), stop());
  });

  async function copy(c: Clip) {
    await invoke('clip_copy', { id: c.id, plain: false });
    copied = c.id;
    setTimeout(() => copied === c.id && (copied = null), 1200);
  }
</script>

<div class="card surface">
  <h3 class="heading">Recent clips</h3>
  {#each clips as c (c.id)}
    <button class="item" title="Click to copy" onclick={() => copy(c)}>
      <Thumb clip={c} />
      <span class="text ellipsis">{title(c) || '(empty)'}</span>
      <span class="meta">{copied === c.id ? 'Copied' : `${kindLabel[c.kind]} · ${relTime(c.created_at, now)}`}</span>
    </button>
  {:else}
    <div class="muted none">Copy something to start</div>
  {/each}
</div>

<style>
  .card { min-width: 0; padding: 12px; display: flex; flex-direction: column; gap: 4px; }
  h3 { margin: 0 0 4px; }
  .item { display: flex; align-items: center; gap: 8px; padding: 6px 12px 6px 8px; background: var(--card-sel); border-radius: var(--r-md); text-align: left; min-width: 0; }
  .item:hover { background: color-mix(in srgb, var(--card-sel), rgb(var(--ink)) 7%); }
  .text { flex: 1; min-width: 0; }
  .meta { color: var(--muted); font-size: var(--fs-xs); white-space: nowrap; }
  .none { padding: 2px 0 4px; }
</style>
