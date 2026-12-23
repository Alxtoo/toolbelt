<script lang="ts">
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Beam from '../../lib/Beam.svelte';
  import Digits from '../../lib/Digits.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import { DAYS, EVERY_DAY, PRESETS, WEEKDAYS, cancelTitle, clock, create, dayNames, left, list, name, pending, repeats, ticker, urgent, type Timer } from './types';

  let timers = $state<Timer[]>([]);
  let now = $state(Date.now());
  let input = $state('');
  let error = $state('');
  // Creator: label shared by presets, the h/m/s duration and the alarm time.
  let label = $state('');
  let dur = $state({ h: 0, m: 10, s: 0 });
  let at = $state('');
  let days = $state(0); // the alarm's weekdays (bits), 0 = once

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
    if (at) run(create({ at: [h, m], days, label }), () => ((label = ''), (at = ''), (days = 0)));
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
    <input bind:value={input} oninput={() => (error = '')} placeholder="25m tea · 1h30 laundry · 14:30 meeting · 7:30 weekdays wake up" spellcheck="false" aria-label="Add timer or alarm" />
    <button type="submit" class="btn primary"><Icon name="plus" /> Add</button>
  </form>

  <section class="creator surface" aria-label="New timer">
    <label class="line"><span class="k">Label</span><input class="small" bind:value={label} placeholder="optional, e.g. tea" maxlength="200" spellcheck="false" /></label>
    <div class="line">
      <span class="k">Start</span>
      <span class="presets">
        {#each PRESETS as p (p)}<button class="chip" onclick={() => startIn(p * 60_000)} title="Start a {p} min timer">{p} min</button>{/each}
      </span>
    </div>
    <form class="line" onsubmit={(e) => (e.preventDefault(), startIn(durMs))}>
      <span class="k">Duration</span>
      <input class="num small" type="number" min="0" max="168" bind:value={dur.h} aria-label="Hours" /> h
      <input class="num small" type="number" min="0" max="59" bind:value={dur.m} aria-label="Minutes" /> m
      <input class="num small" type="number" min="0" max="59" bind:value={dur.s} aria-label="Seconds" /> s
      <button type="submit" class="btn small primary" disabled={durMs <= 0}><Icon name="play" /> Start</button>
    </form>
    <form class="line" onsubmit={(e) => (e.preventDefault(), setAlarm())}>
      <span class="k">Alarm at</span>
      <input class="time small" type="time" bind:value={at} aria-label="Alarm time" />
      <button type="submit" class="btn small primary" disabled={!at}><Icon name="alarm" /> Set alarm</button>
      <span class="hint">{days ? `repeats: ${dayNames(days)}` : 'today, or tomorrow if that time has passed'}</span>
    </form>
    <div class="line">
      <span class="k">Repeat</span>
      <div class="seg" role="group" aria-label="Repeat the alarm on">
        {#each DAYS as day, i (day)}
          {@const on = !!(days & (1 << i))}
          <label class:on title={day}><input type="checkbox" checked={on} aria-label={day} onchange={() => (days ^= 1 << i)} />{day[0]}</label>
        {/each}
      </div>
      <button class="chip" aria-pressed={days === EVERY_DAY} onclick={() => (days = days === EVERY_DAY ? 0 : EVERY_DAY)}>Every day</button>
      <button class="chip" aria-pressed={days === WEEKDAYS} onclick={() => (days = days === WEEKDAYS ? 0 : WEEKDAYS)}>Weekdays</button>
    </div>
  </section>
  {#if error}<div class="error">{error}</div>{/if}

  <h3 class="heading">Active</h3>
  {#each active as t (t.id)}
    {@const paused = t.state === 'paused'}
    <div class="row surface" class:running={!paused}>
      {#if urgent(t, now)}<Beam />{/if}
      <Icon name={t.kind === 'alarm' ? 'alarm' : 'clock'} />
      <span class="label ellipsis">{name(t)}</span>
      <span class="muted">{repeats(t) || `${t.kind === 'alarm' ? 'Alarm' : 'Timer'} · ${paused ? 'Paused' : clock(t.due_at)}`}</span>
      <span class="left" class:paused><Digits text={left(t, now)} /></span>
      <button class="chip" title="Add 1 minute" onclick={() => act('timer_extend', t, { ms: 60_000 })}>+1</button>
      <button class="chip" title="Add 5 minutes" onclick={() => act('timer_extend', t, { ms: 300_000 })}>+5</button>
      {#if t.kind === 'timer'}
        <button class="icon-btn small" title={paused ? 'Resume' : 'Pause'} aria-label="{paused ? 'Resume' : 'Pause'} {name(t)}"
          onclick={() => act(paused ? 'timer_resume' : 'timer_pause', t)}><Icon name={paused ? 'play' : 'pause'} /></button>
      {/if}
      <button class="icon-btn small danger" title={cancelTitle(t)} aria-label="{cancelTitle(t)}: {name(t)}" onclick={() => act('timer_cancel', t)}><Icon name="x" /></button>
    </div>
  {:else}
    <div class="empty muted">No timers running</div>
  {/each}

  <h3 class="heading">
    <span class="grow">Recent</span>
    {#if recent.length}<button class="btn small quiet clear" onclick={() => invoke('timer_clear')}>Clear</button>{/if}
  </h3>
  {#each recent as t (t.id)}
    <div class="row surface" class:fired={t.state === 'fired'}>
      {#if t.state === 'fired'}<Beam />{/if}
      <Icon name="clock" />
      <span class="label ellipsis">{name(t)}</span>
      <span class="muted" title={new Date(t.due_at).toLocaleString()}>{t.state === 'fired' ? 'Fired' : 'Done'} · {relTime(t.due_at, now)}</span>
      {#if t.state === 'fired'}
        <button class="btn small" onclick={() => act('timer_snooze', t)}>Snooze 5 min</button>
        <button class="btn small" onclick={() => invoke('timer_dismiss', { id: t.id })}>Dismiss</button>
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
  .error { padding: 4px 2px 0; }
  h3 { display: flex; align-items: center; margin: 16px 0 4px; }
  .grow { flex: 1; }
  .clear { font-weight: 400; letter-spacing: 0; text-transform: none; }
  .row { position: relative; display: flex; align-items: center; gap: 8px; flex-shrink: 0; padding: 8px 12px; border-radius: var(--r-md); color: var(--muted); }
  .row:hover { background: var(--card-hover); }
  .running > :global(svg) { color: var(--amber); }
  .fired > :global(svg) { color: var(--red); }
  .label { flex: 1; min-width: 0; color: var(--text); }
  .left { font-variant-numeric: tabular-nums; color: var(--amber); min-width: 64px; text-align: right; }
  .left.paused { color: var(--muted); }
  .creator { display: flex; flex-direction: column; gap: 6px; margin-top: 8px; padding: 12px; }
  .line { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; color: var(--muted); }
  .line .k { width: 64px; flex: none; font-size: var(--fs-sm); }
  label.line input { flex: 1; }
  .presets { display: flex; flex-wrap: wrap; gap: 4px; }
  .num { width: 58px; }
  .time { width: 110px; }
  .line .btn { margin-left: 4px; }
  .seg > label { width: 28px; padding: 0; }
  .hint { font-size: var(--fs-xs); }
  .empty { padding: 12px 16px; }
</style>
