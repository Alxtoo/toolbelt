<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { PRESETS, create, left, list, name, pending, ticker, type Timer } from './types';

  // big: the Overview's timer list; otherwise the flyout tile (next timer, "+N more", add on click).
  let { big = false }: { big?: boolean } = $props();
  let timers = $state<Timer[]>([]);
  let now = $state(Date.now());
  let input = $state('');
  let error = $state('');
  let adding = $state(false);

  const fired = $derived(timers.filter((t) => t.state === 'fired'));
  // Running (soonest first), then paused.
  const active = $derived(timers.filter(pending).sort((a, b) => Number(a.state === 'paused') - Number(b.state === 'paused') || a.due_at - b.due_at));
  const running = $derived(timers.some((t) => t.state === 'active'));
  const shown = $derived([...fired, ...active]);
  const next = $derived(shown[0]);

  const load = async () => (timers = await list());

  onMount(() => {
    load();
    const uns = [listen('timers-changed', load), listen('flyout-shown', () => ((adding = false), load()))];
    const stop = ticker(() => (now = Date.now()));
    return () => (uns.forEach((u) => u.then((f) => f())), stop());
  });

  async function preset(min: number) {
    try {
      await create({ ms: min * 60_000 });
      error = '';
      adding = false;
    } catch (err) {
      error = String(err);
    }
  }

  async function add() {
    try {
      await invoke('timer_add', { input });
      input = '';
      error = '';
      adding = false;
    } catch (err) {
      error = String(err);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    // Keep Enter/arrows/Delete away from the clipboard list's window shortcuts; Esc still closes.
    if (e.key !== 'Escape') e.stopPropagation();
    if (e.key === 'Enter') add();
  }

  const cancel = (t: Timer) => invoke('timer_cancel', { id: t.id });
  const dismiss = (t: Timer) => invoke('timer_dismiss', { id: t.id });
  const focus = (el: HTMLInputElement, on: boolean) => void (on && el.focus());
</script>

{#snippet field(autofocus: boolean)}
  {#if !big}
    <div class="presets" role="group" aria-label="Start a timer">
      {#each PRESETS as p (p)}<button class="chip" title="Start a {p} min timer" onclick={() => preset(p)}>{p}m</button>{/each}
    </div>
  {/if}
  <input bind:value={input} {onkeydown} oninput={() => (error = '')} onkeyup={(e) => e.key === 'Escape' && (adding = false)}
    use:focus={autofocus} placeholder="25m tea · 14:30 meeting" spellcheck="false" aria-label="Add timer" />
  {#if error}<div class="error">{error}</div>{/if}
{/snippet}

<div class="card" class:big class:running class:fired={fired.length > 0}>
  {#if big}
    <h3>Timers</h3>
    {#each shown as t (t.id)}
      <div class="row" class:fired={t.state === 'fired'}>
        <span class="label ellipsis">{name(t)}</span>
        {#if t.state === 'fired'}
          <button class="dismiss" onclick={() => dismiss(t)}>Dismiss</button>
        {:else}
          <span class="left">{left(t, now)}</span>
          <button class="x" title="Cancel" aria-label="Cancel {name(t)}" onclick={() => cancel(t)}><Icon name="x" size={12} /></button>
        {/if}
      </div>
    {:else}
      <div class="muted none">No timers running</div>
    {/each}
    {@render field(false)}
  {:else}
    <div class="row head" class:fired={next?.state === 'fired'}>
      <span class="label ellipsis">{next ? name(next) : 'Timers'}</span>
      {#if next && pending(next)}
        <button class="x" title="Cancel" aria-label="Cancel {name(next)}" onclick={() => cancel(next)}><Icon name="x" size={12} /></button>
      {/if}
    </div>
    {#if next?.state === 'fired'}
      <button class="dismiss big-btn" onclick={() => dismiss(next)}>Dismiss</button>
    {:else if next}
      <span class="countdown" class:paused={next.state === 'paused'} title={next.state === 'paused' ? 'Paused' : undefined}>{left(next, now)}</span>
    {:else}
      <span class="countdown muted">None</span>
    {/if}
    {#if adding}
      {@render field(true)}
      <button class="add" onclick={() => (adding = false)}>close</button>
    {:else}
      <div class="foot">
        {#if shown.length > 1}<span>+{shown.length - 1} more ·</span>{/if}
        <button class="add" onclick={() => (adding = true)}><Icon name="plus" size={11} /> add…</button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .card {
    position: relative;
    min-width: 0;
    padding: 6px 8px 8px 13px;
    background: var(--card);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .card::before {
    content: '';
    position: absolute;
    left: 0; top: 7px; bottom: 7px;
    width: 3px;
    border-radius: 2px;
    background: var(--grey);
    transition: background var(--fast);
  }
  .card.running::before { background: var(--amber); }
  .card.fired::before { background: var(--red); }
  .card.big { padding: 10px 12px 12px 15px; gap: 4px; }
  h3 { margin: 0 0 4px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .row { display: flex; align-items: center; gap: 6px; min-height: 22px; }
  .head .label { color: var(--muted); font-size: 12px; }
  .label { flex: 1; min-width: 0; }
  .big .label { font-weight: 600; }
  .row.fired .label { color: var(--red); }
  .countdown { font: 600 18px/1.3 'Segoe UI', sans-serif; font-variant-numeric: tabular-nums; color: var(--amber); }
  .countdown.paused { color: var(--muted); }
  .left { font-weight: 600; font-size: 15px; font-variant-numeric: tabular-nums; color: var(--amber); }
  .x { color: var(--muted); padding: 3px; display: flex; }
  .x:hover { color: var(--red); }
  .dismiss { padding: 1px 8px; background: var(--card-sel); font-size: 12px; }
  .big-btn { align-self: flex-start; margin: 2px 0; color: var(--red); }
  .foot { display: flex; align-items: center; gap: 2px; color: var(--muted); font-size: 12px; }
  .add { display: flex; align-items: center; gap: 3px; padding: 1px 4px; color: var(--muted); font-size: 12px; }
  .add:hover { color: var(--text); }
  .none { padding: 2px 0 4px; }
  input { padding: 4px 8px; font-size: 12px; min-width: 0; margin-top: 2px; }
  .error { color: var(--red); font-size: 11px; }
  .presets { display: flex; flex-wrap: wrap; gap: 3px; margin-top: 2px; }
  .chip { padding: 1px 6px; font-size: 11.5px; background: var(--card-sel); font-variant-numeric: tabular-nums; }
  .chip:hover { filter: brightness(1.3); }
</style>
