<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import { clock, left, list, name, ticker, type Timer } from './types';

  let timers = $state<Timer[]>([]);
  let now = $state(Date.now());
  let input = $state('');
  let error = $state('');

  const active = $derived(timers.filter((t) => t.state === 'active'));
  const recent = $derived(timers.filter((t) => t.state !== 'active'));

  const load = async () => (timers = await list());

  onMount(() => {
    load();
    const un = listen('timers-changed', load);
    const stop = ticker(() => (now = Date.now()));
    return () => (un.then((f) => f()), stop());
  });

  async function add(e: SubmitEvent) {
    e.preventDefault();
    try {
      await invoke('timer_add', { input });
      input = '';
      error = '';
    } catch (err) {
      error = String(err);
    }
  }
</script>

<div class="page">
  <form onsubmit={add}>
    <input bind:value={input} oninput={() => (error = '')} placeholder="25m tea · 1h30 laundry · 2h 15m · 14:30 meeting" spellcheck="false" aria-label="Add timer or alarm" />
    <button type="submit" class="primary"><Icon name="plus" /> Add</button>
  </form>
  {#if error}<div class="error">{error}</div>{/if}

  <h3>Active</h3>
  {#each active as t (t.id)}
    <div class="row running">
      <span class="bar"></span>
      <Icon name="clock" />
      <span class="label ellipsis">{name(t)}</span>
      <span class="muted">{t.kind === 'alarm' ? 'Alarm' : 'Timer'} · {clock(t.due_at)}</span>
      <span class="left">{left(t, now)}</span>
      <button class="tool" title="Cancel" aria-label="Cancel {name(t)}" onclick={() => invoke('timer_cancel', { id: t.id })}><Icon name="x" /></button>
    </div>
  {:else}
    <div class="empty muted">No timers running</div>
  {/each}

  <h3>
    <span class="grow">Recent</span>
    {#if recent.length}<button class="clear" onclick={() => invoke('timer_clear')}>Clear</button>{/if}
  </h3>
  {#each recent as t (t.id)}
    <div class="row" class:fired={t.state === 'fired'}>
      <span class="bar"></span>
      <Icon name="clock" />
      <span class="label ellipsis">{name(t)}</span>
      <span class="muted" title={new Date(t.due_at).toLocaleString()}>{t.state === 'fired' ? 'Fired' : 'Done'} · {relTime(t.due_at, now)}</span>
      {#if t.state === 'fired'}
        <button class="dismiss" onclick={() => invoke('timer_dismiss', { id: t.id })}>Dismiss</button>
      {/if}
    </div>
  {:else}
    <div class="empty muted">Nothing yet</div>
  {/each}
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 4px; max-width: 720px; }
  form { display: flex; gap: 8px; }
  form input { flex: 1; }
  .primary { display: flex; align-items: center; gap: 4px; background: var(--card-sel); padding: 6px 14px; border: 1px solid var(--border); }
  .error { color: var(--red); font-size: 12px; padding: 4px 2px 0; }
  h3 { display: flex; align-items: center; margin: 14px 0 4px; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .grow { flex: 1; }
  .clear { font-size: 11px; letter-spacing: 0; text-transform: none; color: var(--muted); }
  .row {
    position: relative; display: flex; align-items: center; gap: 10px; flex-shrink: 0;
    padding: 8px 10px 8px 14px; background: var(--card); border-radius: 8px; color: var(--muted);
  }
  .row:hover { background: var(--card-hover); }
  .bar { position: absolute; left: 0; top: 6px; bottom: 6px; width: 3px; border-radius: 2px; background: var(--grey); }
  .running .bar { background: var(--amber); }
  .fired .bar { background: var(--red); }
  .running :global(svg) { color: var(--amber); }
  .fired :global(svg) { color: var(--red); }
  .label { flex: 1; min-width: 0; color: var(--text); }
  .left { font-variant-numeric: tabular-nums; color: var(--amber); min-width: 64px; text-align: right; }
  .tool { padding: 4px; display: flex; }
  .tool:hover { color: var(--red); }
  .dismiss { padding: 2px 10px; background: var(--card-sel); color: var(--text); }
  .empty { padding: 10px 14px; }
</style>
