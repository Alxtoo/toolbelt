<script lang="ts">
  // Flyout "island" (FL-1): the flyout header with a small dark pill at its left that springs open on news (a fired
  // alarm, a new code, a new timer, a new track), shrinks back after a few seconds and stays compact while the thing is
  // still relevant. Hovering the pill (or keyboard focus on it) grows it down into a card under the header, in the
  // layout flow: the item in detail with its controls (a track: cover, title, progress, previous / play-pause / next;
  // a timer: countdown and cancel; an alarm: Dismiss; a code: copy), plus a compact media row when something plays
  // and the island holds something else. Click on the pill or the card's title: that page in the main window.
  // Priority: lib/island.ts. Motion only on change or while hovered, none in a hidden window or with reduced motion.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, type Snippet } from 'svelte';
  import { copy, live, remaining, status, type Code } from '../modules/mail/types';
  import Progress from '../modules/media/Progress.svelte';
  import { control, track, type Control, type NowPlaying } from '../modules/media/types';
  import { left, list, name, pending, ticker, type Timer } from '../modules/timers/types';
  import Digits from './Digits.svelte';
  import Icon from './Icon.svelte';
  import Marquee from './Marquee.svelte';
  import { pick, type IslandItem } from './island';

  // size: the header's icon size (the pill is as tall as the header buttons, --hb). mediaCard: the flyout's own
  // "Now playing" card is on, so the track isn't repeated here. children: the header's buttons, right of the pill.
  let { show, size = 20, mediaCard = false, children }: { show: (module: string) => boolean; size?: number; mediaCard?: boolean; children?: Snippet } = $props();
  let timers = $state<Timer[]>([]);
  let codes = $state<Code[]>([]);
  let np = $state<NowPlaying | null>(null);
  let now = $state(Date.now());
  let error = $state('');

  const picked = $derived(pick(show('timers') ? timers : [], show('mail') ? codes : [], show('media') ? np : null, now));
  const icon = { alarm: 'alarm', code: 'key-round', timer: 'clock' } as const;

  // Expanded while the pointer is on the pill or the card, or keyboard focus is in either; leaving both closes it
  // after a short grace, so moving from the pill down into the card doesn't close it. Mouse clicks focus buttons too,
  // so only keyboard focus (:focus-visible) counts. While expanded, the last item stays if it goes away (pausing
  // the track from the card mustn't pull the card from under the pointer).
  let hover = $state(false);
  let focus = $state(false);
  let expanded = $state(false);
  let grace: number | undefined;
  $effect(() => {
    clearTimeout(grace);
    if (hover || focus) expanded = true;
    else grace = window.setTimeout(() => (expanded = false), 200);
  });
  let pillEl = $state<HTMLElement>();
  let cardEl = $state<HTMLElement>();
  const inside = (n: EventTarget | null) => n instanceof Node && !!(pillEl?.contains(n) || cardEl?.contains(n));
  const focusin = (e: FocusEvent) => (focus = (e.target as Element).matches(':focus-visible'));
  const focusout = (e: FocusEvent) => void (inside(e.relatedTarget) || (focus = false));

  let held = $state<IslandItem | null>(null);
  $effect(() => {
    if (picked) held = picked;
  });
  const item = $derived(picked ?? (expanded ? held : null));
  // The card has something to add (with the "Now playing" card on, a track has nothing more to show here).
  const detail = $derived(!!item && !(item.kind === 'media' && mediaCard));
  // Something plays and the island holds something else: a compact media row under the item. Held while expanded,
  // so pausing from the row doesn't pull it away.
  let rowHeld = $state(false);
  $effect(() => {
    if (np?.playing) rowHeld = true;
    else if (!expanded) rowHeld = false;
  });
  const mediaRow = $derived(!!np && rowHeld && show('media') && !mediaCard && item?.kind !== 'media');
  const down = $derived(expanded && detail);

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

  // The pill's width follows its content's natural width, so the CSS spring can animate between two lengths.
  // Compact, it's capped so it stays a pill next to the header buttons; open on news, it takes the room.
  const COMPACT_MAX = 180;
  let natural = $state(0);
  let room = $state(0);
  const width = $derived(Math.min(natural, room));

  const act = (cmd: Control) => control(cmd).then(() => (error = ''), (e) => (error = String(e)));
  const page = () => item && invoke('open_main', { view: item.view });
  // The card's timer as it is now (cancelled: gone from the list; dismissed: still listed, a while).
  const tl = $derived(item?.timer ? timers.find((t) => t.id === item.timer!.id) : undefined);
  const sub = $derived(np ? [np.artist, np.title ? np.app : ''].filter(Boolean).join(' · ') : '');

  onMount(() => {
    const loadTimers = async () => (timers = await list());
    const loadMail = async () => (codes = (await status()).codes);
    loadTimers();
    loadMail();
    const reset = () => (clearTimeout(grace), (hover = focus = expanded = false), (error = ''));
    const uns = [listen('timers-changed', loadTimers), listen('mail-changed', loadMail), listen('flyout-shown', () => (loadTimers(), loadMail(), reset()))];
    const stop = track((v) => ((np = v), (now = Date.now())));
    return () => (uns.forEach((u) => u.then((f) => f())), stop(), clearTimeout(closeTimer), clearTimeout(grace));
  });
  // Countdown, code expiry and the track's progress: tick only while a timer runs, a code is still valid or the card
  // shows a playing track (and the flyout is shown). A boolean, so the ticker restarts only when it flips.
  const ticking = $derived(timers.some((t) => t.state === 'active') || codes.some((c) => live(c, now)) || (down && !!np?.playing && !!np.timeline));
  $effect(() => {
    if (ticking) return ticker(() => (now = Date.now()));
  });
</script>

<!-- --hb: the header's button squares and the pill's height, from the icon size (16/20/24 -> 26/30/34). -->
<header style:--hb="{size + 10}px">
  <div class="room" bind:clientWidth={room}>
    {#if item}
      <div class="island {item.kind}" class:open class:down role="group" aria-label={item.long} style:width="{width}px" bind:this={pillEl}
        onpointerenter={() => (hover = true)} onpointerleave={() => (hover = false)} onfocusin={focusin} onfocusout={focusout}>
        <span class="inner" bind:clientWidth={natural} style:max-width="{open ? room : Math.min(room, COMPACT_MAX)}px">
          <button class="main" title={detail ? undefined : item.long} aria-label="{item.long}: open" aria-expanded={detail ? down : undefined} aria-controls={detail ? 'island-card' : undefined} onclick={page}>
            {@render glyph(size)}
            <Marquee text={open ? item.long : item.short} run={open} />
          </button>
        </span>
      </div>
    {/if}
  </div>
  {#if item && detail}
    <!-- In the DOM right after the pill (Tab goes pill -> card -> buttons); `order` puts it on its own line below. -->
    <div class="expand" class:on={down} id="island-card" role="group" aria-label="{item.long}: details" style:--pw="{width}px" inert={!down} bind:this={cardEl}
      onpointerenter={() => (hover = true)} onpointerleave={() => (hover = false)} onfocusin={focusin} onfocusout={focusout}>
      <div class="clip">
        <div class="card {item.kind}">
          {#if item.kind === 'media'}
            {#if np}{@render media(np)}{:else}<button class="head" onclick={page}><Marquee text={item.long} run={down} /></button>{/if}
          {:else if item.timer}
            {@const t = tl ?? item.timer}
            {@const gone = !tl || tl.state === 'dismissed'}
            <div class="row">
              <button class="head" onclick={page}>
                <span class="info">
                  <span class="label ellipsis">{name(t)}</span>
                  {#if gone}<span class="sub">Done</span>
                  {:else if t.state === 'fired'}<span class="big">Done</span>
                  {:else}<span class="big countdown" class:paused={t.state === 'paused'}><Digits text={left(t, now)} /></span>{/if}
                </span>
              </button>
              {#if !gone && t.state === 'fired'}
                <button class="text-btn" onclick={() => invoke('timer_dismiss', { id: t.id })}>Dismiss</button>
              {:else if !gone && pending(t)}
                <button class="ctl" title="Cancel" aria-label="Cancel {name(t)}" onclick={() => invoke('timer_cancel', { id: t.id })}><Icon name="x" size={16} /></button>
              {/if}
            </div>
          {:else if item.code}
            {@const c = item.code}
            <div class="row">
              <button class="head" onclick={page}>
                <span class="info">
                  <span class="label ellipsis">Code · {c.sender}</span>
                  <span class="big code"><Digits text={c.code} /></span>
                </span>
              </button>
              <button class="ctl" title="Copy" aria-label="Copy code" onclick={() => copy(c)}><Icon name="copy" size={16} /></button>
            </div>
            <div class="expiry"><span style:width="{remaining(c, now) * 100}%"></span></div>
          {/if}
          {#if mediaRow && np}
            <div class="mini">
              <button class="mini-title" title={np.title || np.app} onclick={() => invoke('open_main', { view: 'media' })}>
                {@render glyph(16, true)}<span class="ellipsis">{np.title || np.app}</span>
              </button>
              {@render controls(np)}
            </div>
          {/if}
          {#if error}<div class="error">{error}</div>{/if}
        </div>
      </div>
    </div>
  {/if}
  {@render children?.()}
</header>

<!-- The pill's glyph: a track shows its cover, or equalizer bars (moving only while it plays). -->
{#snippet glyph(px: number, media = false)}
  {#if media || item?.kind === 'media'}
    {#if np?.cover}<img class="thumb" src={np.cover} alt="" style:width="{px}px" style:height="{px}px" />
    {:else}<span class="bars" class:playing={np?.playing} style:--px="{px}px" aria-hidden="true"><i></i><i></i><i></i><i></i></span>{/if}
  {:else if item}
    <Icon name={icon[item.kind]} size={px} />
  {/if}
{/snippet}

{#snippet controls(np: NowPlaying)}
  <span class="controls">
    <button class="ctl" title="Previous" aria-label="Previous" disabled={!np.can_prev} onclick={() => act('media_prev')}><Icon name="prev" size={16} /></button>
    <button class="ctl" title={np.playing ? 'Pause' : 'Play'} aria-label={np.playing ? 'Pause' : 'Play'} disabled={!np.can_play_pause} onclick={() => act('media_play_pause')}>
      <Icon name={np.playing ? 'pause' : 'play'} size={16} />
    </button>
    <button class="ctl" title="Next" aria-label="Next" disabled={!np.can_next} onclick={() => act('media_next')}><Icon name="next" size={16} /></button>
  </span>
{/snippet}

{#snippet media(np: NowPlaying)}
  <div class="row">
    <button class="head" title={np.title || np.app} onclick={page}>
      <span class="cover">
        {#if np.cover}<img src={np.cover} alt="" />{:else}<span class="bars" class:playing={np.playing} style:--px="22px" aria-hidden="true"><i></i><i></i><i></i><i></i></span>{/if}
      </span>
      <span class="info">
        <span class="title"><Marquee text={np.title || np.app} run={down} /></span>
        {#if sub}<span class="sub ellipsis">{sub}</span>{/if}
      </span>
    </button>
    {@render controls(np)}
  </div>
  {#if np.timeline}<div class="progress"><Progress {np} {now} onerror={(e) => (error = e)} /></div>{/if}
{/snippet}

<style>
  header {
    /* A spring (CSS linear()): a quick open with a small overshoot. Shared by the pill's width and the card's height. */
    --spring: linear(0, 0.012, 0.05 2.6%, 0.19 5.6%, 0.56 14%, 0.78 21%, 0.91 28%, 0.99 35%, 1.03 42%, 1.045 50%, 1.03 62%, 1.005 80%, 1);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    column-gap: 6px;
    padding: 8px 8px 6px;
    color: var(--muted);
  }
  /* Icon buttons: square, the icon centred, as tall as the pill; never squeezed (the pill's room shrinks instead). */
  header > :global(button) { flex: none; display: flex; align-items: center; justify-content: center; width: var(--hb); height: var(--hb); padding: 0; }
  .room { flex: 1; min-width: 0; display: flex; justify-content: flex-start; }
  .island {
    position: relative; flex: none; height: var(--hb, 30px); overflow: hidden; border-radius: calc(var(--hb, 30px) / 2);
    background: var(--island); box-shadow: inset 0 0 0 1px rgb(var(--ink) / 0.08); color: var(--text);
    transition: width 520ms var(--spring), border-radius 160ms ease-out;
  }
  .island:hover, .island.down { background: var(--island-hover); }
  /* Expanded: the pill's bottom goes square and flows straight down into the card. */
  .island.down { border-bottom-left-radius: 0; border-bottom-right-radius: 0; box-shadow: none; }
  .inner { position: absolute; left: 0; top: 0; height: 100%; width: max-content; display: flex; align-items: center; }
  .main {
    flex: 1; min-width: 0; height: 100%; display: flex; align-items: center; gap: 6px; padding: 0 12px 0 10px;
    border-radius: inherit; background: none; color: inherit; font-size: 13px; font-variant-numeric: tabular-nums;
  }
  .main:focus-visible { outline-offset: -2px; } /* inside the pill's clip */
  .main :global(.marquee) { color: var(--text); }
  .island.alarm { color: var(--red); }
  .island.code { color: var(--green); }
  .island.timer { color: var(--amber); }
  .island.timer:not(.open) .main :global(.marquee) { color: var(--amber); }
  .thumb { flex: none; border-radius: 4px; object-fit: cover; display: block; }

  /* Equalizer bars: four bars in an icon-sized box, in currentColor; they move only while the track plays. */
  .bars { flex: none; width: var(--px); height: var(--px); display: flex; align-items: flex-end; justify-content: center; gap: calc(var(--px) * 0.1); padding: calc(var(--px) * 0.16) 0; box-sizing: border-box; }
  .bars i { width: calc(var(--px) * 0.13); height: 45%; border-radius: 1px; background: currentColor; transform-origin: bottom; }
  .bars i:nth-child(2) { height: 85%; }
  .bars i:nth-child(3) { height: 60%; }
  .bars i:nth-child(4) { height: 75%; }
  @keyframes eq {
    from { transform: scaleY(0.3); }
    to { transform: scaleY(1); }
  }
  @media (prefers-reduced-motion: no-preference) {
    .bars.playing i { height: 100%; animation: eq 760ms ease-in-out infinite alternate; }
    .bars.playing i:nth-child(2) { animation-duration: 540ms; animation-delay: -200ms; }
    .bars.playing i:nth-child(3) { animation-duration: 880ms; animation-delay: -450ms; }
    .bars.playing i:nth-child(4) { animation-duration: 640ms; animation-delay: -120ms; }
    :global(:root[data-hidden]) .bars i { animation: none; }
  }

  /* The expanded island: its own line under the header row, as wide as the flyout's cards, growing in height
     (grid rows 0fr -> 1fr) with the spring. A neck as wide as the pill joins the two, so it reads as the pill
     itself flowing down. */
  .expand {
    order: 1; flex: 0 0 100%; position: relative; display: grid; grid-template-rows: 0fr; margin-top: 0;
    transition: grid-template-rows 520ms var(--spring), margin-top 160ms ease-out;
  }
  .expand.on { grid-template-rows: 1fr; margin-top: 6px; }
  .expand.on::before { content: ''; position: absolute; left: 0; top: -7px; width: var(--pw); height: 8px; background: var(--island-hover); }
  .clip { min-height: 0; overflow: hidden; border-radius: 0 14px 14px 14px; background: var(--island-hover); color: var(--text); }
  .card { display: flex; flex-direction: column; gap: 8px; padding: 10px 10px 10px 12px; }
  .row { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .head {
    flex: 1; min-width: 0; display: flex; align-items: center; gap: 10px; padding: 0; text-align: left;
    background: none; color: inherit; border-radius: 6px;
  }
  .head:hover { background: none; }
  .head:hover .title, .head:hover .label { text-decoration: underline; text-decoration-color: rgb(var(--ink) / 0.3); }
  .cover { flex: none; width: 48px; height: 48px; border-radius: 8px; overflow: hidden; display: grid; place-items: center; background: rgb(var(--ink) / 0.08); color: var(--muted); }
  .cover img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .title { font-weight: 600; font-size: 13.5px; color: var(--text); }
  .label { font-size: 12px; color: var(--muted); }
  .sub { font-size: 12px; color: var(--muted); }
  .big { font: 600 20px/1.25 'Segoe UI', sans-serif; font-variant-numeric: tabular-nums; }
  .card.alarm .big { color: var(--red); }
  .countdown { color: var(--amber); }
  .countdown.paused { color: var(--muted); }
  .big.code { font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 0.08em; color: var(--text); user-select: none; } /* copy via the button: it keeps the code out of Win+V */
  .expiry { height: 3px; border-radius: 2px; background: rgb(var(--ink) / 0.1); }
  .expiry span { display: block; height: 100%; border-radius: 2px; background: var(--green); transition: width 1s linear; }
  .controls { flex: none; display: flex; gap: 2px; }
  .ctl { flex: none; display: grid; place-items: center; width: 30px; height: 30px; padding: 0; border-radius: 50%; background: none; color: var(--text); }
  .ctl:hover:not(:disabled) { background: rgb(var(--ink) / 0.1); }
  .ctl:disabled { opacity: 0.35; cursor: default; }
  .text-btn { flex: none; padding: 4px 12px; border-radius: 14px; font-size: 12px; background: rgb(var(--ink) / 0.1); color: var(--red); }
  .progress { margin-top: -4px; }
  .mini { display: flex; align-items: center; gap: 6px; min-width: 0; padding-top: 8px; border-top: 1px solid rgb(var(--ink) / 0.08); }
  .mini-title { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; padding: 0; background: none; color: var(--text); font-size: 12.5px; text-align: left; }
  .mini-title:hover { background: none; text-decoration: underline; text-decoration-color: rgb(var(--ink) / 0.3); }
  .error { color: var(--red); font-size: 11px; }

  :global(:root[data-hidden]) .island, :global(:root[data-hidden]) .expand { transition: none; }
  @media (prefers-reduced-motion: reduce) {
    .island, .expand { transition: none; }
  }
</style>
