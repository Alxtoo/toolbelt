<script lang="ts">
  // Flyout "island": a small dark pill in the header that springs open on news (a fired alarm, a new code, a new
  // timer, a new track), shrinks back after a few seconds and stays compact while the thing is still relevant.
  // Click: that page in the main window. Priority: lib/island.ts. Motion only on change (width spring), none in a
  // hidden window or with reduced motion.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { live, status, type Code } from '../modules/mail/types';
  import { track, type NowPlaying } from '../modules/media/types';
  import { list, ticker, type Timer } from '../modules/timers/types';
  import Icon from './Icon.svelte';
  import { pick } from './island';

  // open: bindable, so the header can make room (it hides its title while the pill is open).
  let { show, open = $bindable(false) }: { show: (module: string) => boolean; open?: boolean } = $props();
  let timers = $state<Timer[]>([]);
  let codes = $state<Code[]>([]);
  let np = $state<NowPlaying | null>(null);
  let now = $state(Date.now());

  const item = $derived(pick(show('timers') ? timers : [], show('mail') ? codes : [], show('media') ? np : null, now));
  const icon = { alarm: 'alarm', code: 'key-round', timer: 'clock', media: 'music' } as const;

  // Open for a few seconds when the item changes (not for what is already there at start).
  let lastKey: string | null | undefined;
  let closeTimer: number | undefined;
  $effect(() => {
    const key = item?.key ?? null;
    if (key === lastKey) return;
    const first = lastKey === undefined;
    lastKey = key;
    clearTimeout(closeTimer);
    open = !first && key !== null;
    if (open) closeTimer = window.setTimeout(() => (open = false), 4000);
  });

  // The pill's width follows its content's natural width, so the CSS spring can animate between two lengths.
  let natural = $state(0);
  let room = $state(0);
  const width = $derived(Math.min(natural, room));

  onMount(() => {
    const loadTimers = async () => (timers = await list());
    const loadMail = async () => (codes = (await status()).codes);
    loadTimers();
    loadMail();
    const uns = [listen('timers-changed', loadTimers), listen('mail-changed', loadMail), listen('flyout-shown', () => (loadTimers(), loadMail()))];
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

<div class="room" bind:clientWidth={room}>
  {#if item}
    <button class="island {item.kind}" class:open style:width="{width}px" title={item.long} aria-label="{item.long}: open"
      onclick={() => invoke('open_main', { view: item.view })}>
      <span class="inner" bind:clientWidth={natural} style:max-width="{open ? room : Math.min(room, 130)}px">
        <Icon name={icon[item.kind]} size={20} />
        <span class="text">{open ? item.long : item.short}</span>
      </span>
    </button>
  {/if}
</div>

<style>
  .room { flex: 1; min-width: 0; display: flex; justify-content: center; }
  .island {
    position: relative; height: 30px; padding: 0; overflow: hidden; border-radius: 15px;
    background: var(--island); box-shadow: inset 0 0 0 1px rgb(var(--ink) / 0.08); color: var(--text);
    /* A spring (CSS linear()): a quick open with a small overshoot. */
    transition: width 520ms linear(0, 0.012, 0.05 2.6%, 0.19 5.6%, 0.56 14%, 0.78 21%, 0.91 28%, 0.99 35%, 1.03 42%, 1.045 50%, 1.03 62%, 1.005 80%, 1);
  }
  .island:hover { background: var(--island-hover); }
  .inner { position: absolute; left: 0; top: 0; height: 100%; width: max-content; display: flex; align-items: center; gap: 6px; padding: 0 12px 0 10px; }
  .text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; font-variant-numeric: tabular-nums; }
  .alarm { color: var(--red); }
  .code { color: var(--green); }
  .timer { color: var(--amber); }
  .island .text { color: var(--text); }
  .timer:not(.open) .text { color: var(--amber); }
  :global(:root[data-hidden]) .island { transition: none; }
  @media (prefers-reduced-motion: reduce) {
    .island { transition: none; }
  }
</style>
