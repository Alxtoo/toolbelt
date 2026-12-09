<script lang="ts">
  // Flyout "island": a small dark pill in the header that springs open on news (a fired alarm, a new code, a new
  // timer, a new track), shrinks back after a few seconds and stays compact while the thing is still relevant.
  // Hover or keyboard focus widens it to the whole room in the header with the long text (and, for media, previous /
  // play-pause / next). Text wider than the pill scrolls (marquee). Click on the text: that page in the main window.
  // Priority: lib/island.ts. Motion only on change or while hovered, none in a hidden window or with reduced motion.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { live, status, type Code } from '../modules/mail/types';
  import { control, track, type Control, type NowPlaying } from '../modules/media/types';
  import { list, ticker, type Timer } from '../modules/timers/types';
  import Icon from './Icon.svelte';
  import { pick, type IslandItem } from './island';

  // size: the header's icon size; the pill is as tall as the header buttons (--hb, set by the header).
  let { show, size = 20 }: { show: (module: string) => boolean; size?: number } = $props();
  let timers = $state<Timer[]>([]);
  let codes = $state<Code[]>([]);
  let np = $state<NowPlaying | null>(null);
  let now = $state(Date.now());

  const picked = $derived(pick(show('timers') ? timers : [], show('mail') ? codes : [], show('media') ? np : null, now));
  const icon = { alarm: 'alarm', code: 'key-round', timer: 'clock', media: 'music' } as const;

  // Hover or focus inside: wide. While wide, the last item stays if it goes away (pausing the track from the pill
  // mustn't pull the pill from under the pointer).
  let hovered = $state(false);
  let focused = $state(false);
  const wide = $derived(hovered || focused);
  let held = $state<IslandItem | null>(null);
  $effect(() => {
    if (picked) held = picked;
  });
  const item = $derived(picked ?? (wide ? held : null));

  // Open for a few seconds when the item changes (not for what is already there at start).
  let open = $state(false);
  let lastKey: string | null | undefined;
  let closeTimer: number | undefined;
  $effect(() => {
    const key = picked?.key ?? null;
    if (key === lastKey) return;
    const first = lastKey === undefined;
    lastKey = key;
    clearTimeout(closeTimer);
    open = !first && key !== null;
    if (open) closeTimer = window.setTimeout(() => (open = false), 4000);
  });

  // The pill's width follows its content's natural width (or the whole room while wide), so the CSS spring can
  // animate between two lengths. Compact, it's capped so it stays a pill next to the header buttons.
  const COMPACT_MAX = 180;
  let natural = $state(0);
  let room = $state(0);
  // Wide, the pill grows over the header buttons too (up to the header's right padding): the title then has real room
  // next to the media controls. Measured when it widens; the flyout doesn't resize while hovered.
  let roomEl = $state<HTMLElement>();
  const full = $derived.by(() => {
    const h = roomEl?.parentElement;
    return wide && roomEl && h ? h.clientWidth - roomEl.offsetLeft - parseFloat(getComputedStyle(h).paddingRight) : room;
  });
  const width = $derived(wide ? full : Math.min(natural, room));

  // Marquee: text wider than its box scrolls left at 30 px/s after a 1 s pause, holds 1 s, returns three times as
  // fast; loops while hovered or open. CSS animation (transform only); the pauses are stops of a linear() easing
  // computed from the measured overflow, so their length doesn't depend on the distance.
  let box = $state<HTMLElement>();
  let run = $state<HTMLElement>();
  let boxW = $state(0);
  let shift = $state(0);
  const text = $derived(item ? (open || wide ? item.long : item.short) : '');
  $effect(() => {
    void text, boxW; // re-measure when either changes; offsetWidth ignores the running transform
    shift = run && box ? Math.max(0, run.offsetWidth - box.clientWidth) : 0;
  });
  const scrolling = $derived((open || wide) && shift > 1);
  const marquee = $derived.by(() => {
    const p = 1000, s = (shift / 30) * 1000, r = s / 3, t = 2 * p + s + r;
    const at = (ms: number) => `${((ms / t) * 100).toFixed(2)}%`;
    return { dur: `${Math.round(t)}ms`, ease: `linear(0, 0 ${at(p)}, 1 ${at(p + s)}, 1 ${at(2 * p + s)}, 0)` };
  });

  const act = (cmd: Control) => control(cmd).catch((e) => console.error('media:', e));

  onMount(() => {
    const loadTimers = async () => (timers = await list());
    const loadMail = async () => (codes = (await status()).codes);
    loadTimers();
    loadMail();
    const uns = [listen('timers-changed', loadTimers), listen('mail-changed', loadMail), listen('flyout-shown', () => (loadTimers(), loadMail(), (hovered = focused = false)))];
    const stop = track((v) => (np = v));
    return () => (uns.forEach((u) => u.then((f) => f())), stop(), clearTimeout(closeTimer));
  });
  // Countdown and code expiry: tick only while a timer runs or a code is still valid (and the flyout is shown). A
  // boolean, so the ticker restarts only when it flips, not on every tick.
  const ticking = $derived(timers.some((t) => t.state === 'active') || codes.some((c) => live(c, now)));
  $effect(() => {
    if (ticking) return ticker(() => (now = Date.now()));
  });
</script>

<div class="room" bind:this={roomEl} bind:clientWidth={room}>
  {#if item}
    <div class="island {item.kind}" class:open={open || wide} role="group" aria-label={item.long} style:width="{width}px"
      onpointerenter={() => (hovered = true)} onpointerleave={() => (hovered = false)}
      onfocusin={() => (focused = true)} onfocusout={(e) => (focused = e.currentTarget.contains(e.relatedTarget as Node | null))}>
      <span class="inner" bind:clientWidth={natural} style:width={wide ? `${full}px` : null}
        style:max-width="{wide ? full : open ? room : Math.min(room, COMPACT_MAX)}px">
        <button class="main" title={item.long} aria-label="{item.long}: open" onclick={() => invoke('open_main', { view: item.view })}>
          <Icon name={icon[item.kind]} {size} />
          <span class="text" class:scrolling bind:this={box} bind:clientWidth={boxW} style:--shift="-{shift}px" style:--dur={marquee.dur} style:--ease={marquee.ease}>
            <span class="run" bind:this={run}>{text}</span>
          </span>
        </button>
        {#if wide && item.kind === 'media' && np}
          <span class="controls">
            <button title="Previous" aria-label="Previous" disabled={!np.can_prev} onclick={() => act('media_prev')}><Icon name="prev" size={16} /></button>
            <button title={np.playing ? 'Pause' : 'Play'} aria-label={np.playing ? 'Pause' : 'Play'} disabled={!np.can_play_pause} onclick={() => act('media_play_pause')}>
              <Icon name={np.playing ? 'pause' : 'play'} size={16} />
            </button>
            <button title="Next" aria-label="Next" disabled={!np.can_next} onclick={() => act('media_next')}><Icon name="next" size={16} /></button>
          </span>
        {/if}
      </span>
    </div>
  {/if}
</div>

<style>
  /* Start-aligned (next to the logo), so widening grows it rightwards over the header buttons. */
  .room { flex: 1; min-width: 0; display: flex; justify-content: flex-start; }
  .island {
    position: relative; z-index: 1; flex: none; height: var(--hb, 30px); overflow: hidden; border-radius: calc(var(--hb, 30px) / 2);
    background: var(--island); box-shadow: inset 0 0 0 1px rgb(var(--ink) / 0.08); color: var(--text);
    /* A spring (CSS linear()): a quick open with a small overshoot. */
    transition: width 520ms linear(0, 0.012, 0.05 2.6%, 0.19 5.6%, 0.56 14%, 0.78 21%, 0.91 28%, 0.99 35%, 1.03 42%, 1.045 50%, 1.03 62%, 1.005 80%, 1);
  }
  .island:hover { background: var(--island-hover); }
  .inner { position: absolute; left: 0; top: 0; height: 100%; width: max-content; display: flex; align-items: center; }
  .main {
    flex: 1; min-width: 0; height: 100%; display: flex; align-items: center; gap: 6px; padding: 0 12px 0 10px;
    border-radius: inherit; background: none; color: inherit;
  }
  .main:focus-visible { outline-offset: -2px; } /* inside the pill's clip */
  .text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; font-variant-numeric: tabular-nums; color: var(--text); }
  .main:has(+ .controls) { padding-right: 6px; }
  .controls { flex: none; display: flex; padding-right: 4px; color: var(--text); }
  .controls button { display: grid; place-items: center; width: calc(var(--hb, 30px) - 8px); height: calc(var(--hb, 30px) - 8px); padding: 0; border-radius: 50%; }
  .controls button:focus-visible { outline-offset: -2px; }
  .controls button:disabled { opacity: 0.35; cursor: default; background: none; }
  .alarm { color: var(--red); }
  .code { color: var(--green); }
  .timer { color: var(--amber); }
  .timer:not(.open) .text { color: var(--amber); }
  @keyframes marquee {
    to { transform: translateX(var(--shift)); }
  }
  @media (prefers-reduced-motion: no-preference) {
    /* Otherwise (and in a hidden window) the text keeps its ellipsis. */
    .scrolling { text-overflow: clip; }
    .scrolling .run { display: inline-block; animation: marquee var(--dur) var(--ease) infinite; }
    :global(:root[data-hidden]) .scrolling .run { animation: none; }
  }
  :global(:root[data-hidden]) .island { transition: none; }
  @media (prefers-reduced-motion: reduce) {
    .island { transition: none; }
  }
</style>
