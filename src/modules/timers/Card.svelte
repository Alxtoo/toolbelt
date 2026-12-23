<script lang="ts">
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Beam from '../../lib/Beam.svelte';
  import Digits from '../../lib/Digits.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { PRESETS, cancelTitle, create, left, list, name, pending, repeats, ticker, urgent, type Timer } from './types';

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
  const snooze = (t: Timer) => invoke('timer_snooze', { id: t.id }).catch((err) => (error = String(err)));
  const focus = (el: HTMLInputElement, on: boolean) => void (on && el.focus());
</script>

{#snippet field(autofocus: boolean)}
  {#if !big}
    <div class="presets" role="group" aria-label="Start a timer">
      {#each PRESETS as p (p)}<button class="chip" title="Start a {p} min timer" onclick={() => preset(p)}>{p}m</button>{/each}
    </div>
  {/if}
  <input class="small" bind:value={input} {onkeydown} oninput={() => (error = '')} onkeyup={(e) => e.key === 'Escape' && (adding = false)}
    use:focus={autofocus} placeholder="25m tea · 14:30 meeting" spellcheck="false" aria-label="Add timer" />
  {#if error}<div class="error">{error}</div>{/if}
{/snippet}

<div class="card surface" class:big>
  {#if big ? shown.some((t) => urgent(t, now)) : next && urgent(next, now)}<Beam />{/if}
  {#if big}
    <h3 class="heading">Timers</h3>
    {#each shown as t (t.id)}
      <div class="row" class:fired={t.state === 'fired'}>
        <span class="label ellipsis">{name(t)}</span>
        {#if repeats(t)}<span class="repeat ellipsis">{repeats(t)}</span>{/if}
        {#if t.state === 'fired'}
          <button class="btn small" onclick={() => snooze(t)}>Snooze 5 min</button>
          <button class="btn small" onclick={() => dismiss(t)}>Dismiss</button>
        {:else}
          <span class="left"><Digits text={left(t, now)} /></span>
          <button class="icon-btn small danger" title={cancelTitle(t)} aria-label="{cancelTitle(t)}: {name(t)}" onclick={() => cancel(t)}><Icon name="x" /></button>
        {/if}
      </div>
    {:else}
      <div class="muted none">No timers running</div>
    {/each}
    {@render field(false)}
  {:else}
    <div class="row head" class:fired={next?.state === 'fired'}>
      <span class="label ellipsis" title={(next && repeats(next)) || undefined}>{next ? name(next) : 'Timers'}</span>
      {#if next && pending(next)}
        <button class="icon-btn small danger" title={cancelTitle(next)} aria-label="{cancelTitle(next)}: {name(next)}" onclick={() => cancel(next)}><Icon name="x" /></button>
      {/if}
    </div>
    {#if next?.state === 'fired'}
      <div class="done">
        <button class="btn small" onclick={() => snooze(next)}>Snooze 5 min</button>
        <button class="btn small stop" onclick={() => dismiss(next)}>Dismiss</button>
      </div>
    {:else if next}
      <span class="countdown" class:paused={next.state === 'paused'} title={next.state === 'paused' ? 'Paused' : undefined}><Digits text={left(next, now)} /></span>
    {:else}
      <span class="countdown muted">None</span>
    {/if}
    {#if adding}
      {@render field(true)}
      <button class="btn small quiet add" onclick={() => (adding = false)}>close</button>
    {:else}
      <div class="foot">
        {#if shown.length > 1}<span>+{shown.length - 1} more ·</span>{/if}
        <button class="btn small quiet add" onclick={() => (adding = true)}><Icon name="plus" /> add…</button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .card { position: relative; min-width: 0; padding: 6px 8px 8px 12px; display: flex; flex-direction: column; gap: 2px; }
  .card.big { padding: 12px; gap: 4px; }
  h3 { margin: 0 0 4px; }
  .row { display: flex; align-items: center; gap: 6px; min-height: var(--h-sm); }
  .head .label { color: var(--muted); font-size: var(--fs-sm); }
  .label { flex: 1; min-width: 0; }
  .big .label { font-weight: 600; }
  .row.fired .label { color: var(--red); }
  .countdown { font: 600 18px/1.3 'Segoe UI', sans-serif; font-variant-numeric: tabular-nums; color: var(--amber); }
  .countdown.muted, .countdown.paused { color: var(--muted); }
  .left { flex: none; font-weight: 600; font-size: var(--fs-lg); font-variant-numeric: tabular-nums; color: var(--amber); }
  .repeat { flex: none; max-width: 60%; color: var(--muted); font-size: var(--fs-sm); }
  .done { display: flex; flex-wrap: wrap; gap: 4px; margin: 2px 0; }
  .done .btn { padding: 0 6px; }
  .stop { color: var(--red); }
  .foot { display: flex; align-items: center; gap: 2px; color: var(--muted); font-size: var(--fs-sm); }
  .add { align-self: flex-start; padding: 0 4px; }
  .none { padding: 2px 0 4px; }
  input { margin-top: 2px; }
  .presets { display: flex; flex-wrap: wrap; gap: 4px; margin-top: 2px; }
  .chip { font-variant-numeric: tabular-nums; }
</style>
