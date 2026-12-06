<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Beam from '../../lib/Beam.svelte';
  import Digits from '../../lib/Digits.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import { PRESETS, clock, create, left, list, name, pending, ticker, urgent, type Timer } from './types';

  let timers = $state<Timer[]>([]);
  let now = $state(Date.now());
  let input = $state('');
  let error = $state('');
  // Creator: label shared by presets, the h/m/s duration and the alarm time.
  let label = $state('');
  let dur = $state({ h: 0, m: 10, s: 0 });
  let at = $state('');

  const active = $derived(timers.filter(pending));
  const recent = $derived(timers.filter((t) => !pending(t)));
  const durMs = $derived(((dur.h || 0) * 3600 + (dur.m || 0) * 60 + (dur.s || 0)) * 1000);

  async function run(p: Promise<unknown>, after?: () => void) {
    try {
      await p;
      error = '';
      after?.();
    } catch (err) {
      error = String(err);
    }
  }
  const startIn = (ms: number) => run(create({ ms, label }), () => (label = ''));
  function setAlarm() {
    const [h, m] = at.split(':').map(Number);
    if (at) run(create({ at: [h, m], label }), () => ((label = ''), (at = '')));
  }
  const act = (cmd: string, t: Timer, extra = {}) => run(invoke(cmd, { id: t.id, ...extra }));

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
  <form class="quick" onsubmit={add}>
    <input bind:value={input} oninput={() => (error = '')} placeholder="25m tea · 1h30 laundry · 2h 15m · 14:30 meeting" spellcheck="false" aria-label="Add timer or alarm" />
    <button type="submit" class="primary"><Icon name="plus" /> Add</button>
  </form>

  <section class="creator" aria-label="New timer">
    <label class="line"><span class="k">Label</span><input bind:value={label} placeholder="optional, e.g. tea" maxlength="200" spellcheck="false" /></label>
    <div class="line">
      <span class="k">Start</span>
      <span class="presets">
        {#each PRESETS as p (p)}<button class="chip" onclick={() => startIn(p * 60_000)} title="Start a {p} min timer">{p} min</button>{/each}
      </span>
    </div>
    <form class="line" onsubmit={(e) => (e.preventDefault(), startIn(durMs))}>
      <span class="k">Duration</span>
      <input class="num" type="number" min="0" max="168" bind:value={dur.h} aria-label="Hours" /> h
      <input class="num" type="number" min="0" max="59" bind:value={dur.m} aria-label="Minutes" /> m
      <input class="num" type="number" min="0" max="59" bind:value={dur.s} aria-label="Seconds" /> s
      <button type="submit" class="go" disabled={durMs <= 0}><Icon name="play" /> Start</button>
    </form>
    <form class="line" onsubmit={(e) => (e.preventDefault(), setAlarm())}>
      <span class="k">Alarm at</span>
      <input class="time" type="time" bind:value={at} aria-label="Alarm time" />
      <button type="submit" class="go" disabled={!at}><Icon name="alarm" /> Set alarm</button>
      <span class="muted hint">today, or tomorrow if that time has passed</span>
    </form>
  </section>
  {#if error}<div class="error">{error}</div>{/if}

  <h3>Active</h3>
  {#each active as t (t.id)}
    {@const paused = t.state === 'paused'}
    <div class="row" class:running={!paused}>
      {#if urgent(t, now)}<Beam />{/if}
      <Icon name={t.kind === 'alarm' ? 'alarm' : 'clock'} />
      <span class="label ellipsis">{name(t)}</span>
      <span class="muted">{t.kind === 'alarm' ? 'Alarm' : 'Timer'} · {paused ? 'Paused' : clock(t.due_at)}</span>
      <span class="left" class:paused><Digits text={left(t, now)} /></span>
      <button class="tool add" title="Add 1 minute" onclick={() => act('timer_extend', t, { ms: 60_000 })}>+1</button>
      <button class="tool add" title="Add 5 minutes" onclick={() => act('timer_extend', t, { ms: 300_000 })}>+5</button>
      {#if t.kind === 'timer'}
        <button class="tool" title={paused ? 'Resume' : 'Pause'} aria-label="{paused ? 'Resume' : 'Pause'} {name(t)}"
          onclick={() => act(paused ? 'timer_resume' : 'timer_pause', t)}><Icon name={paused ? 'play' : 'pause'} /></button>
      {/if}
      <button class="tool cancel" title="Cancel" aria-label="Cancel {name(t)}" onclick={() => act('timer_cancel', t)}><Icon name="x" /></button>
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
      {#if t.state === 'fired'}<Beam />{/if}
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
  .quick { display: flex; gap: 8px; }
  .quick input { flex: 1; }
  .primary { display: flex; align-items: center; gap: 4px; background: var(--card-sel); padding: 6px 14px; border: 1px solid var(--border); }
  .error { color: var(--red); font-size: 12px; padding: 4px 2px 0; }
  h3 { display: flex; align-items: center; margin: 14px 0 4px; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .grow { flex: 1; }
  .clear { font-size: 11px; letter-spacing: 0; text-transform: none; color: var(--muted); }
  .row {
    position: relative; display: flex; align-items: center; gap: 10px; flex-shrink: 0;
    padding: 8px 10px; background: var(--card); box-shadow: inset 0 0 0 1px var(--edge); border-radius: 8px; color: var(--muted);
  }
  .row:hover { background: var(--card-hover); }
  .running > :global(svg) { color: var(--amber); }
  .fired > :global(svg) { color: var(--red); }
  .label { flex: 1; min-width: 0; color: var(--text); }
  .left { font-variant-numeric: tabular-nums; color: var(--amber); min-width: 64px; text-align: right; }
  .left.paused { color: var(--muted); }
  .tool { padding: 4px; display: flex; color: var(--muted); }
  .tool:hover { color: var(--text); }
  .tool.cancel:hover { color: var(--red); }
  .tool.add { font-size: 11px; padding: 3px 6px; background: var(--card-sel); }
  .creator { display: flex; flex-direction: column; gap: 6px; margin-top: 8px; padding: 10px 12px; background: var(--card); box-shadow: inset 0 0 0 1px var(--edge); border-radius: 8px; }
  .line { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; color: var(--muted); }
  .line .k { width: 64px; flex: none; font-size: 12px; }
  .line input { padding: 4px 8px; }
  label.line input { flex: 1; min-width: 0; }
  .presets { display: flex; flex-wrap: wrap; gap: 4px; }
  .chip { background: var(--card-sel); color: var(--text); padding: 3px 9px; font-size: 12px; }
  .chip:hover { filter: brightness(1.25); }
  .num { width: 58px; }
  .time { width: 110px; }
  .go { display: flex; align-items: center; gap: 4px; background: var(--card-sel); color: var(--text); border: 1px solid var(--border); padding: 3px 10px; margin-left: 4px; }
  .go:disabled { opacity: 0.4; cursor: default; }
  .hint { font-size: 11px; }
  .dismiss { padding: 2px 10px; background: var(--card-sel); color: var(--text); }
  .empty { padding: 10px 14px; }
</style>
