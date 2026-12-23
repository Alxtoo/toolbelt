<script lang="ts">
  // Flyout "island" (FL-1): the flyout header with a small dark pill at its left that springs open on news (a fired
  // alarm, a new code, a new timer, a new track), shrinks back after a few seconds and stays compact while the thing is
  // still relevant. Hovering the pill (or keyboard focus on it) swells the island itself into one "night glass" bubble
  // over the whole top of the flyout (the header buttons fade away behind it; the content below is pushed down): the
  // item in detail with its controls (a track: cover, title, progress, previous / play-pause / next; a timer: countdown
  // and cancel; an alarm: Dismiss; a code: copy), plus a compact media row when something plays and the island holds
  // something else, and a volume pop-up for the playing app. Its background is a style picked in FL-2 (the cover's
  // colours, the blurred cover, Night, Aurora, Sunset, Ocean, Mono glass). Click on the pill or the bubble's title: that
  // page in the main window. Priority and palettes: lib/island.ts. Motion only on change or while open, none in a hidden
  // window or with reduced motion.
  import { invoke } from './ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, type Snippet } from 'svelte';
  import { copy, live, remaining, status, type Code } from '../modules/mail/types';
  import Progress from '../modules/media/Progress.svelte';
  import { control, track, type Control, type NowPlaying } from '../modules/media/types';
  import { left, list, name, pending, ticker, type Timer } from '../modules/timers/types';
  import Digits from './Digits.svelte';
  import Icon from './Icon.svelte';
  import Marquee from './Marquee.svelte';
  import { BASES, dim, GLOW_LEVELS, glows, hues, pick, scene, VEIL, type IslandItem } from './island';
  import { latest } from './latest';
  import type { Settings } from './types';

  // size: the header's icon size (the pill is as tall as the header buttons, --hb). mediaCard: the flyout's own
  // "Now playing" card is on, so the track isn't repeated here. look: the settings with the island's style fields.
  // children: the header's buttons, right of the pill.
  let { show, size = 20, mediaCard = false, look = null, children }: {
    show: (module: string) => boolean; size?: number; mediaCard?: boolean; look?: Settings | null; children?: Snippet;
  } = $props();
  let timers = $state<Timer[]>([]);
  let codes = $state<Code[]>([]);
  let np = $state<NowPlaying | null>(null);
  let now = $state(Date.now());
  let error = $state('');

  const picked = $derived(pick(show('timers') ? timers : [], show('mail') ? codes : [], show('media') ? np : null, now));
  const icon = { alarm: 'alarm', code: 'key-round', timer: 'clock' } as const;

  // Expanded while the pointer is on the island or keyboard focus is in it; leaving closes it after a short grace.
  // Mouse clicks focus buttons too, so only keyboard focus (:focus-visible) counts. While expanded, the last item
  // stays if it goes away (pausing the track from the bubble mustn't pull it from under the pointer).
  let hover = $state(false);
  let focus = $state(false);
  let expanded = $state(false);
  let grace: number | undefined;
  $effect(() => {
    clearTimeout(grace);
    if (hover || focus) expanded = true;
    else grace = window.setTimeout(() => (expanded = false), 200);
  });
  let islandEl = $state<HTMLElement>();
  const focusin = (e: FocusEvent) => (focus = (e.target as Element).matches(':focus-visible'));
  const focusout = (e: FocusEvent) => void ((e.relatedTarget instanceof Node && islandEl?.contains(e.relatedTarget)) || (focus = false));

  let held = $state<IslandItem | null>(null);
  $effect(() => {
    if (picked) held = picked;
  });
  const item = $derived(picked ?? (expanded ? held : null));
  // The bubble has something to add (with the "Now playing" card on, a track has nothing more to show here).
  const detail = $derived(!!item && !(item.kind === 'media' && mediaCard));
  // Something plays and the island holds something else: a compact media row under the item. Held while expanded,
  // so pausing from the row doesn't pull it away.
  let rowHeld = $state(false);
  $effect(() => {
    if (np?.playing) rowHeld = true;
    else if (!expanded) rowHeld = false;
  });
  const mediaRow = $derived(!!np && rowHeld && show('media') && !mediaCard && item?.kind !== 'media');

  // Warm-up: the first time the GPU draws the bubble it compiles its render pipelines (Skia Graphite on Dawn, measured
  // ~0.5-1 s of shader work: the first open stalled for 50-170 ms, later ones never). So the bubble is drawn once,
  // unseen, while the window is hidden and idle (opening, then closing, with their motion), and again after a style
  // change; the first real open finds them ready.
  let hiddenWin = $state(document.documentElement.hasAttribute('data-hidden'));
  let warm = $state<'' | 'open' | 'close'>('');
  let warmedStyle: string | null = null;
  const down = $derived((expanded || warm === 'open') && detail);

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

  // Sizes the CSS springs animate between. Compact: the pill's content's natural width, capped so it stays a pill
  // next to the header buttons (open on news, it takes the room). Expanded: the header's width inside its 8 px
  // margins, and the bubble content's height (laid out at that full width all along, so nothing reflows as it swells).
  const COMPACT_MAX = 180;
  let natural = $state(0);
  let room = $state(0);
  let headerW = $state(0);
  let fullH = $state(0);
  const width = $derived(Math.min(natural, room));

  // The background (FL-2): the style's base gradient and three glows. Cover glow: the cover's colours (sampled once per
  // cover on a tiny canvas); Blurred cover: the cover itself under a dark veil; both are Night without a cover. A timer,
  // code or alarm puts its state colour first. Glow intensity sets the glows' brightness (or the veil's darkness).
  const style = $derived(look?.island_style ?? 'cover');
  const level = $derived(look?.island_glow ?? 'normal');
  $effect(() => {
    if (expanded) warmedStyle = style; // a real open warmed it too
    if (!hiddenWin) return void (warm = ''); // never seen
    if (!detail || warmedStyle === style) return;
    const s = style;
    let t: number | undefined;
    const idle = requestIdleCallback(() => {
      warm = 'open';
      t = window.setTimeout(() => ((warm = 'close'), (t = window.setTimeout(() => ((warm = ''), (warmedStyle = s)), 400))), 600);
    }, { timeout: 3000 });
    return () => (cancelIdleCallback(idle), clearTimeout(t), (warm = ''));
  });
  const art = $derived(item?.kind === 'media' ? (np?.cover ?? null) : null);
  const blurred = $derived(style === 'blur' && !!art);
  const base = $derived(hues(scene(style), level));
  let coverPx = $state<Uint8ClampedArray | null>(null);
  let sampled: string | null = null;
  $effect(() => {
    const src = np?.cover ?? null;
    if (src === sampled) return;
    sampled = src;
    coverPx = null;
    if (!src) return;
    const img = new Image();
    img.onload = () => {
      if (sampled !== src) return;
      try {
        const c = document.createElement('canvas');
        c.width = c.height = 24;
        const g = c.getContext('2d', { willReadFrequently: true })!;
        g.drawImage(img, 0, 0, 24, 24);
        coverPx = g.getImageData(0, 0, 24, 24).data;
      } catch {
        coverPx = null; // a tainted or broken image: the style's own palette
      }
    };
    img.src = src;
  });
  const STATE = { alarm: [239, 90, 90], code: [52, 211, 120], timer: [242, 179, 61] } as const;
  const palette = $derived(
    item && item.kind !== 'media' ? [dim([...STATE[item.kind]], GLOW_LEVELS[level]), base[0], base[1]]
    : style === 'cover' && art && coverPx ? glows(coverPx, GLOW_LEVELS[level], base)
    : base,
  );

  // Volume (MD-5): YTM Revamped's own volume over its control pipe; null (no speaker) for any other player or when the
  // client doesn't answer. The speaker button opens a slider pop-up over the controls; it closes after 3 s without
  // interaction, on Esc, or with the bubble.
  type Volume = { level: number; muted: boolean };
  const volName = 'YTM Revamped';
  const ytm = $derived(!!np && /^YtmRevamped\.Gpui\.\d+$/i.test(np.id));
  let vol = $state<Volume | null>(null);
  let volOpen = $state(false);
  let volIdle: number | undefined;
  let holding = false;
  let speakerEl = $state<HTMLButtonElement>();
  let rangeEl = $state<HTMLInputElement>();
  const speaker = $derived(!vol || vol.muted || vol.level === 0 ? 'volume-x' : vol.level < 50 ? 'volume-1' : 'volume-2');
  // Read when the bubble opens on a YTM Revamped track, and when the session or track changes (a client that starts or
  // stops answering shows or hides the speaker). Another player: no speaker, no call.
  const volKey = $derived(down && item?.kind === 'media' && np && ytm ? `${np.id}\n${np.title}` : null);
  $effect(() => {
    if (!ytm) vol = null;
  });
  $effect(() => {
    const key = volKey;
    if (!key) return;
    invoke<Volume | null>('media_volume_get').then((v) => volKey === key && (vol = v), () => volKey === key && (vol = null));
  });
  $effect(() => {
    if (!down) closeVol(false);
  });
  const setVol = (args: { level?: number; muted?: boolean }) =>
    invoke<Volume>('media_volume_set', args).then(
      // While the slider moves, it keeps its own level (a reply can be older than the thumb).
      (v) => (vol = volOpen && args.level !== undefined && vol ? { ...v, level: vol.level } : v),
      (e) => (error = String(e)),
    );
  const pushLevel = latest((level: number) => setVol(level > 0 ? { level, muted: false } : { level }), 50); // ≤ 20 calls/s
  function setLevel(level: number) {
    if (!vol) return;
    level = Math.max(0, Math.min(100, Math.round(level)));
    vol = { ...vol, level, muted: level > 0 ? false : vol.muted };
    pushLevel(level);
    poke();
  }
  function poke() {
    clearTimeout(volIdle);
    volIdle = window.setTimeout(() => (holding ? poke() : closeVol(true)), 3000);
  }
  function openVol(focus: boolean) {
    volOpen = true;
    poke();
    if (focus) requestAnimationFrame(() => rangeEl?.focus());
  }
  function closeVol(refocus: boolean) {
    clearTimeout(volIdle);
    if (!volOpen) return;
    const inside = !!rangeEl?.parentElement?.contains(document.activeElement);
    volOpen = false;
    if (refocus && inside) requestAnimationFrame(() => speakerEl?.focus());
  }
  function volKeys(e: KeyboardEvent) {
    e.stopPropagation(); // the clip list's window shortcuts and the flyout's Esc stay out of it
    const step = { ArrowUp: 5, ArrowRight: 5, ArrowDown: -5, ArrowLeft: -5 }[e.key];
    if (e.key === 'Escape') closeVol(true);
    else if (step && e.target === rangeEl) setLevel(vol!.level + step);
    else return poke();
    e.preventDefault();
  }
  const hold = () => {
    holding = true;
    poke();
    window.addEventListener('pointerup', () => ((holding = false), poke()), { once: true });
  };
  // Wheel over the speaker or the slider: ±5 (non-passive, so the flyout doesn't scroll).
  function wheel(node: HTMLElement) {
    const on = (e: WheelEvent) => {
      if (!vol || !e.deltaY) return;
      e.preventDefault();
      if (!volOpen) openVol(false);
      setLevel(vol.level + (e.deltaY < 0 ? 5 : -5));
    };
    node.addEventListener('wheel', on, { passive: false });
    return { destroy: () => node.removeEventListener('wheel', on) };
  }

  const act = (cmd: Control) => control(cmd).then(() => (error = ''), (e) => (error = String(e)));
  const page = () => item && invoke('open_main', { view: item.view });
  // The bubble's timer as it is now (cancelled: gone from the list; dismissed: still listed, a while).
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
    const shown = () => (hiddenWin = document.documentElement.hasAttribute('data-hidden'));
    document.addEventListener('window-shown', shown); // main.ts, on every hide / show
    return () => (uns.forEach((u) => u.then((f) => f())), stop(), clearTimeout(closeTimer), clearTimeout(grace), clearTimeout(volIdle), document.removeEventListener('window-shown', shown));
  });
  // Countdown, code expiry and the track's progress: tick only while a timer runs, a code is still valid or the bubble
  // shows a playing track (and the flyout is shown). A boolean, so the ticker restarts only when it flips.
  const ticking = $derived(timers.some((t) => t.state === 'active') || codes.some((c) => live(c, now)) || (down && !!np?.playing && !!np.timeline));
  $effect(() => {
    if (ticking) return ticker(() => (now = Date.now()));
  });
</script>

<!-- --hb: the header's button squares and the pill's height, from the icon size (16/20/24 -> 26/30/34). -->
<header class:down class:warm={!!warm} style:--hb="{size + 10}px" bind:clientWidth={headerW}>
  {#if item}
    <!-- First in the DOM (Tab: pill -> bubble -> header buttons); positioned over the header row. -->
    <div class="island {item.kind} s-{blurred ? 'blur' : scene(style)}" class:open class:down class:detail class:stars={look?.island_stars ?? true}
      class:still={!(look?.island_motion ?? true)} role="group" aria-label={item.long} bind:this={islandEl}
      style:width="{down ? headerW - 16 : width}px" style:height={down ? `${Math.max(fullH, size + 10)}px` : null}
      style:--g1={palette[0]} style:--g2={palette[1]} style:--g3={palette[2]} style:--fw="{headerW - 16}px" style:--base={BASES[scene(style)]}
      onpointerenter={() => (hover = true)} onpointerleave={() => (hover = false)} onfocusin={focusin} onfocusout={focusout}>
      <span class="glass" aria-hidden="true">
        {#if blurred}<img class="art" src={art} alt="" /><span class="veil" style:--veil={VEIL[level]}></span>{/if}
        <i></i><i></i><i></i>
      </span>
      <span class="inner" bind:clientWidth={natural} style:max-width="{open ? room : Math.min(room, COMPACT_MAX)}px">
        <button class="main" title={detail ? undefined : item.long} aria-label="{item.long}: open" aria-expanded={detail ? down : undefined} aria-controls={detail ? 'island-card' : undefined} onclick={page}>
          {@render glyph(size)}
          <Marquee text={open ? item.long : item.short} run={open && !down} />
        </button>
      </span>
      {#if detail}
        <div class="full {item.kind}" id="island-card" role="group" aria-label="{item.long}: details" inert={!down} bind:offsetHeight={fullH}>
          {#if item.kind === 'media'}
            {#if np}{@render media(np)}{:else}<button class="head" onclick={page}><span class="title rise"><Marquee text={item.long} run={down} /></span></button>{/if}
          {:else if item.timer}
            {@const t = tl ?? item.timer}
            {@const gone = !tl || tl.state === 'dismissed'}
            <div class="row">
              <button class="head" onclick={page}>
                <span class="tile pop"><Icon name={icon[item.kind]} size={22} /></span>
                <span class="info">
                  <span class="label ellipsis rise">{name(t)}</span>
                  {#if gone}<span class="sub rise" style:--i="1">Done</span>
                  {:else if t.state === 'fired'}<span class="big rise" style:--i="1">Done</span>
                  {:else}<span class="big countdown rise" style:--i="1" class:paused={t.state === 'paused'}><Digits text={left(t, now)} /></span>{/if}
                </span>
              </button>
              {#if !gone && t.state === 'fired'}
                <button class="text-btn later pop" style:--i="2" onclick={() => invoke('timer_snooze', { id: t.id }).catch(() => {})}>Snooze 5 min</button>
                <button class="text-btn pop" style:--i="2" onclick={() => invoke('timer_dismiss', { id: t.id })}>Dismiss</button>
              {:else if !gone && pending(t)}
                <button class="ctl pop" style:--i="2" title="Cancel" aria-label="Cancel {name(t)}" onclick={() => invoke('timer_cancel', { id: t.id })}><Icon name="x" size={16} /></button>
              {/if}
            </div>
          {:else if item.code}
            {@const c = item.code}
            <div class="row">
              <button class="head" onclick={page}>
                <span class="tile pop"><Icon name={icon.code} size={22} /></span>
                <span class="info">
                  <span class="label ellipsis rise">Code · {c.sender}</span>
                  <span class="big code rise" style:--i="1"><Digits text={c.code} /></span>
                </span>
              </button>
              <button class="ctl pop" style:--i="2" title="Copy" aria-label="Copy code" onclick={() => copy(c)}><Icon name="copy" size={16} /></button>
            </div>
            <div class="expiry rise" style:--i="3"><span style:width="{remaining(c, now) * 100}%"></span></div>
          {/if}
          {#if mediaRow && np}
            <div class="mini rise" style:--i="3">
              <button class="mini-title" title={np.title || np.app} onclick={() => invoke('open_main', { view: 'media' })}>
                {@render glyph(16, true)}<span class="ellipsis">{np.title || np.app}</span>
              </button>
              {@render controls(np)}
            </div>
          {/if}
          {#if error}<div class="error">{error}</div>{/if}
        </div>
      {/if}
    </div>
  {/if}
  <div class="bar">
    <div class="room" bind:clientWidth={room}></div>
    <div class="buttons" inert={down}>{@render children?.()}</div>
  </div>
  <!-- The bubble's extra height, in the layout flow: it pushes the content below down with the same spring. -->
  <div class="grow" style:height="{down ? Math.max(0, fullH - size - 10) : 0}px"></div>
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

{#snippet controls(np: NowPlaying, big = false)}
  <span class="controls" class:big>
    <button class="ctl" title="Previous" aria-label="Previous" disabled={!np.can_prev} onclick={() => act('media_prev')}><Icon name="prev" size={big ? 20 : 16} /></button>
    <button class="ctl play" title={np.playing ? 'Pause' : 'Play'} aria-label={np.playing ? 'Pause' : 'Play'} disabled={!np.can_play_pause} onclick={() => act('media_play_pause')}>
      <Icon name={np.playing ? 'pause' : 'play'} size={big ? 20 : 16} />
    </button>
    <button class="ctl" title="Next" aria-label="Next" disabled={!np.can_next} onclick={() => act('media_next')}><Icon name="next" size={big ? 20 : 16} /></button>
  </span>
{/snippet}

{#snippet media(np: NowPlaying)}
  <button class="head" title={np.title || np.app} onclick={page}>
    <span class="cover pop">
      {#if np.cover}<img src={np.cover} alt="" />{:else}<span class="bars" class:playing={np.playing} style:--px="26px" aria-hidden="true"><i></i><i></i><i></i><i></i></span>{/if}
    </span>
    <span class="info">
      <span class="title rise" style:--i="1"><Marquee text={np.title || np.app} run={down} /></span>
      {#if sub}<span class="sub ellipsis rise" style:--i="2">{sub}</span>{/if}
    </span>
  </button>
  {#if np.timeline}<div class="progress rise" style:--i="3"><Progress {np} {now} onerror={(e) => (error = e)} /></div>{/if}
  <div class="transport pop" class:vol-open={volOpen && vol} style:--i="4">
    {@render controls(np, true)}
    {#if vol}
      <button class="ctl speaker" bind:this={speakerEl} title="Volume · {volName} {vol.muted ? 'muted' : `${vol.level}%`}" aria-label="Volume ({volName})"
        aria-expanded={volOpen} aria-controls="island-volume" onclick={(e) => (volOpen ? closeVol(false) : openVol(true))} use:wheel>
        <Icon name={speaker} size={18} />
      </button>
    {/if}
    {#if volOpen && vol}
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions (keys and pointer only keep it open / close it) -->
      <div class="volume" id="island-volume" role="group" aria-label="{volName} volume" onkeydown={volKeys} onpointerdown={hold} onpointermove={poke} use:wheel>
        <button class="ctl" title={vol.muted ? 'Unmute' : 'Mute'} aria-label="Mute {volName}" aria-pressed={vol.muted}
          onclick={() => (poke(), setVol({ muted: !vol!.muted }))}>
          <Icon name={speaker} size={18} />
        </button>
        <input type="range" min="0" max="100" step="1" value={vol.level} bind:this={rangeEl} class:muted={vol.muted} style:--v="{vol.level}%"
          aria-label="{volName} volume" aria-valuetext="{vol.level}%{vol.muted ? ', muted' : ''}" oninput={(e) => setLevel(+e.currentTarget.value)} />
        <span class="pct"><span class="who ellipsis">{volName}</span> {vol.level}%</span>
      </div>
    {/if}
  </div>
{/snippet}

<style>
  header {
    /* Damped springs as CSS linear() (sampled from x(t) = 1 - e^(-ζt)(cos + ζ/√(1-ζ²) sin)): the bubble's height and
       corners (ζ 0.6, ~9 % overshoot), its width (ζ 0.72, ~4 %: it stays inside the flyout's 8 px margin), the inner
       pops (ζ 0.5) and the pill's width on news (the 0.5 spring). Closing is a quick ease with no overshoot. */
    --spring: linear(0, 0.012, 0.05 2.6%, 0.19 5.6%, 0.56 14%, 0.78 21%, 0.91 28%, 0.99 35%, 1.03 42%, 1.045 50%, 1.03 62%, 1.005 80%, 1);
    --spring-h: linear(0, 0.091, 0.294, 0.526, 0.737, 0.901, 1.01, 1.071, 1.093, 1.091, 1.074, 1.052, 1.031, 1.014, 1.002, 0.995, 0.992, 0.991, 0.992, 0.994, 0.996, 0.998, 1);
    --spring-w: linear(0, 0.064, 0.208, 0.383, 0.553, 0.702, 0.821, 0.91, 0.971, 1.009, 1.029, 1.037, 1.038, 1.034, 1.027, 1.021, 1.014, 1.009, 1.005, 1.002, 1, 0.999, 1);
    --spring-pop: linear(0, 0.13, 0.41, 0.71, 0.949, 1.097, 1.158, 1.155, 1.117, 1.067, 1.023, 0.992, 0.977, 0.974, 0.978, 0.986, 0.993, 0.999, 1.003, 1.004, 1.004, 1.003, 1);
    --settle: cubic-bezier(0.32, 0.72, 0, 1);
    --open: 500ms;
    position: relative;
    flex-shrink: 0;
    padding: 8px 8px 6px;
    color: var(--muted);
  }
  .bar { display: flex; align-items: center; gap: 6px; height: var(--hb); }
  .room { flex: 1; min-width: 0; align-self: stretch; }
  .buttons {
    flex: none; display: flex; align-items: center; gap: 6px; transform-origin: 100% 50%;
    transition: opacity 180ms ease-out 80ms, transform 260ms var(--settle) 60ms;
  }
  /* Behind the bubble: they fade and shrink a little, and are inert. */
  .down .buttons { opacity: 0; transform: scale(0.9); transition: opacity 140ms ease-out, transform 260ms var(--settle); }
  /* Icon buttons: square, the icon centred, as tall as the pill; never squeezed (the pill's room shrinks instead). */
  .buttons > :global(button) { flex: none; display: flex; align-items: center; justify-content: center; width: var(--hb); height: var(--hb); padding: 0; }
  .grow { transition: height 260ms var(--settle); }
  .down .grow { transition: height var(--open) var(--spring-h); }

  /* The island: always dark ("night glass", in both colour modes), so it carries its own light-on-dark tokens. */
  .island {
    --text: #f3f4f8; --muted: #c3c7d1; --ink: 255 255 255; --green: #4ade8a; --amber: #f5bd52; --red: #ff8a8a;
    --focus: #8ab4ff; --card-hover: rgb(255 255 255 / 0.1); --tip: #000d;
    position: absolute; z-index: 2; left: 8px; top: 8px; height: var(--hb); overflow: hidden; isolation: isolate;
    border-radius: calc(var(--hb) / 2); color: var(--text);
    background: var(--base); /* the style's dark gradient (lib/island.ts BASES) */
    backdrop-filter: blur(18px) saturate(1.5);
    box-shadow: 0 0 0 0 transparent;
    transition: width 280ms var(--settle), height 280ms var(--settle), border-radius 280ms var(--settle), box-shadow 280ms ease-out;
  }
  /* The faint light edge, over everything inside. */
  .island::after {
    content: ''; position: absolute; inset: 0; z-index: 3; border-radius: inherit; pointer-events: none;
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.13), inset 0 0 0 1px rgb(255 255 255 / 0.07);
  }
  .island.open { transition: width 520ms var(--spring), box-shadow 280ms ease-out; }
  .island.down {
    border-radius: 22px; box-shadow: 0 14px 32px -12px rgb(0 0 0 / 0.55), 0 2px 6px rgb(0 0 0 / 0.2);
    transition: width calc(var(--open) - 30ms) var(--spring-w), height var(--open) var(--spring-h), border-radius var(--open) var(--spring-h), box-shadow 300ms ease-out;
  }
  .island:has(.main:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; }

  /* Night glass: soft blurred glows (the cover's colours, or the style's hues) and a few faint stars (`stars`). A hint on
     the pill; full and slowly drifting while open (and shown, motion allowed and not `still`): no animation runs while
     it's closed. */
  .glass { position: absolute; inset: 0; z-index: 0; border-radius: inherit; pointer-events: none; opacity: 0.5; transition: opacity 300ms ease-out; }
  .island.detail:hover .glass { opacity: 0.75; }
  .down .glass { opacity: 1; }
  /* Each glow: a radial gradient (no filter: cheap to draw, and drifting is a compositor transform). */
  .glass i { position: absolute; border-radius: 50%; background: radial-gradient(closest-side, var(--g), transparent); animation: drift1 17s ease-in-out infinite alternate paused; }
  .glass i:nth-child(1) { --g: var(--g1); left: -20%; top: -70%; width: 78%; height: 190%; }
  .glass i:nth-child(2) { --g: var(--g2); right: -22%; top: -50%; width: 66%; height: 170%; opacity: 0.9; animation-name: drift2; animation-duration: 23s; }
  .glass i:nth-child(3) { --g: var(--g3); left: 18%; bottom: -95%; width: 72%; height: 160%; opacity: 0.8; animation-name: drift3; animation-duration: 29s; }
  /* Glass sheen: a faint light on the top half (its top alpha is SHEEN in lib/island.ts: the contrast test counts it). */
  .glass::before { content: ''; position: absolute; inset: 0; z-index: 1; border-radius: inherit; background: linear-gradient(rgb(255 255 255 / 0.05), rgb(255 255 255 / 0.015) 40%, transparent 60%); }
  .island.down:not(.still) :is(.glass i, .art) { animation-play-state: running; }
  /* Aurora: three long ribbons across, tilted. */
  .s-aurora .glass i:nth-child(1) { left: -30%; top: -45%; width: 150%; height: 90%; rotate: -9deg; }
  .s-aurora .glass i:nth-child(2) { left: -15%; right: auto; top: 18%; width: 140%; height: 70%; rotate: -5deg; }
  .s-aurora .glass i:nth-child(3) { left: -25%; bottom: -60%; width: 150%; height: 100%; rotate: -12deg; }
  /* Sunset: the warm light low on the left, pink right, purple overhead. */
  .s-sunset .glass i:nth-child(1) { left: -25%; top: auto; bottom: -80%; width: 95%; height: 190%; }
  .s-sunset .glass i:nth-child(2) { right: -25%; top: -20%; width: 70%; height: 180%; }
  .s-sunset .glass i:nth-child(3) { left: 20%; bottom: auto; top: -110%; width: 80%; height: 170%; }
  /* Ocean: deep blue from above, cyan rising from below. */
  .s-ocean .glass i:nth-child(1) { left: -15%; top: -90%; width: 110%; height: 180%; }
  .s-ocean .glass i:nth-child(2) { right: -20%; top: auto; bottom: -95%; width: 80%; height: 180%; }
  .s-ocean .glass i:nth-child(3) { left: -20%; bottom: -70%; width: 70%; height: 150%; }
  /* Mono glass: graphite, only a soft neutral sheen. */
  .s-mono .glass i:nth-child(1) { left: -10%; top: -110%; width: 120%; height: 190%; }
  .s-mono .glass i:nth-child(3) { opacity: 0.5; }
  /* Blurred cover: the cover itself, scaled up and heavily blurred, under a dark veil (VEIL in lib/island.ts). */
  .art {
    position: absolute; left: -25%; top: -60%; width: 150%; height: 220%; object-fit: cover; filter: blur(26px) saturate(1.4);
    animation: drift-art 31s ease-in-out infinite alternate paused;
  }
  .veil { position: absolute; inset: 0; background: linear-gradient(rgb(8 9 20 / var(--veil)), rgb(8 9 20 / calc(var(--veil) + 0.1))); }
  .s-blur .glass i { display: none; }
  @keyframes drift-art { to { transform: translate(-6%, 5%) scale(1.12); } }
  .glass::after {
    content: ''; position: absolute; inset: 0; opacity: 0; transition: opacity 400ms ease-out;
    background:
      radial-gradient(circle at 14% 78%, rgb(255 255 255 / 0.55) 0 0.6px, transparent 1.3px),
      radial-gradient(circle at 37% 18%, rgb(255 255 255 / 0.4) 0 0.5px, transparent 1.2px),
      radial-gradient(circle at 63% 62%, rgb(255 255 255 / 0.35) 0 0.5px, transparent 1.2px),
      radial-gradient(circle at 82% 26%, rgb(255 255 255 / 0.5) 0 0.6px, transparent 1.3px),
      radial-gradient(circle at 91% 84%, rgb(255 255 255 / 0.3) 0 0.5px, transparent 1.2px),
      radial-gradient(circle at 52% 90%, rgb(255 255 255 / 0.3) 0 0.5px, transparent 1.2px);
  }
  .island.down.stars .glass::after { opacity: 1; }
  @keyframes drift1 { to { transform: translate(28%, 14%) scale(1.15); } }
  @keyframes drift2 { to { transform: translate(-24%, 18%) scale(0.88); } }
  @keyframes drift3 { to { transform: translate(-20%, -16%) scale(1.2); } }

  /* The pill's own content: cross-fades out as the bubble's fades in, so the item shows once. */
  .inner { position: absolute; z-index: 1; left: 0; top: 0; height: var(--hb); width: max-content; display: flex; align-items: center; transition: opacity 160ms ease-out 90ms; }
  .down .inner { opacity: 0; pointer-events: none; transition: opacity 90ms ease-out; }
  .main {
    flex: 1; min-width: 0; height: 100%; display: flex; align-items: center; gap: 6px; padding: 0 12px 0 10px;
    border-radius: inherit; background: none; color: inherit; font-size: 13px; font-variant-numeric: tabular-nums;
  }
  .main:hover { background: none; }
  .main:focus-visible { outline: none; } /* the island draws the ring */
  .main :global(.marquee) { color: var(--text); }
  .island.alarm .main { color: var(--red); }
  .island.code .main { color: var(--green); }
  .island.timer .main { color: var(--amber); }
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
    :global(:root[data-hidden]) .bars i, .island:not(.down) .full .bars i { animation: none; }
  }

  /* The bubble's content: laid out at the full width from the start (the island's overflow clips it while it swells),
     invisible and inert while closed. Opening, its parts come in one after another (--i): the cover / tile pops from
     0.85 with a spring, the text rises, the controls pop. Only `backwards` fill: nothing stays transformed at rest. */
  .full {
    position: absolute; z-index: 1; left: 0; top: 0; width: var(--fw); display: flex; flex-direction: column; gap: 10px;
    padding: 12px 12px 12px; opacity: 0; transition: opacity 90ms ease-out;
  }
  .down .full { opacity: 1; transition: opacity 120ms ease-out 30ms; }
  @keyframes pop { from { opacity: 0; transform: scale(0.85); } }
  @keyframes rise { from { opacity: 0; transform: translateY(7px); } }
  .down .pop { animation: pop 380ms var(--spring-pop) calc(50ms + var(--i, 0) * 40ms) backwards; }
  .down .rise { animation: rise 300ms var(--settle) calc(50ms + var(--i, 0) * 40ms) backwards; }

  .row { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .head {
    flex: 1; min-width: 0; display: flex; align-items: center; gap: 12px; padding: 0; text-align: left;
    background: none; color: inherit; border-radius: 10px;
  }
  .head:hover { background: none; }
  .head:hover .title, .head:hover .label { text-decoration: underline; text-decoration-color: rgb(var(--ink) / 0.35); }
  .cover {
    flex: none; width: 56px; height: 56px; border-radius: 12px; overflow: hidden; display: grid; place-items: center;
    background: rgb(255 255 255 / 0.08); color: var(--text); box-shadow: 0 6px 16px -6px rgb(0 0 0 / 0.6), inset 0 0 0 1px rgb(255 255 255 / 0.08);
  }
  .cover img { width: 100%; height: 100%; object-fit: cover; display: block; }
  /* A timer / code / alarm: its icon in a small glass tile, in its state colour. */
  .tile {
    flex: none; width: 44px; height: 44px; border-radius: 14px; display: grid; place-items: center;
    background: rgb(255 255 255 / 0.08); box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.1);
  }
  .full.alarm .tile { color: var(--red); }
  .full.code .tile { color: var(--green); }
  .full.timer .tile { color: var(--amber); }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .title { display: block; font-weight: 600; font-size: 14px; color: var(--text); }
  .label { font-size: 12px; color: var(--muted); }
  .sub { font-size: 12px; color: var(--muted); }
  .big { font: 600 22px/1.2 'Segoe UI', sans-serif; font-variant-numeric: tabular-nums; }
  .full.alarm .big { color: var(--red); }
  .countdown { color: var(--amber); }
  .countdown.paused { color: var(--muted); }
  .big.code { font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 0.08em; color: var(--text); user-select: none; } /* copy via the button: it keeps the code out of Win+V */
  .expiry { height: 3px; border-radius: 2px; background: rgb(var(--ink) / 0.12); }
  .expiry span { display: block; height: 100%; border-radius: 2px; background: var(--green); }
  .controls { flex: none; display: flex; align-items: center; gap: 2px; }
  .ctl { flex: none; display: grid; place-items: center; width: 30px; height: 30px; padding: 0; border-radius: 50%; background: none; color: var(--text); }
  .ctl:hover:not(:disabled) { background: rgb(var(--ink) / 0.12); }
  .ctl:disabled { opacity: 0.35; cursor: default; }
  .transport { display: flex; justify-content: center; margin-top: -4px; }
  .controls.big { gap: 14px; }
  .controls.big .ctl { width: 36px; height: 36px; }
  /* The bubble's main action: a white disc. */
  .controls.big .play { width: 40px; height: 40px; background: rgb(255 255 255 / 0.92); color: #0d0e1c; box-shadow: 0 4px 14px -4px rgb(0 0 0 / 0.5); }
  .controls.big .play:hover:not(:disabled) { background: #fff; }
  .text-btn { flex: none; padding: 5px 14px; border-radius: 14px; font-size: 12px; background: rgb(255 255 255 / 0.12); color: var(--red); }
  .text-btn.later { color: inherit; }
  .text-btn:hover { background: rgb(255 255 255 / 0.18); }
  .progress { margin: -2px 2px 0; }
  .mini { display: flex; align-items: center; gap: 6px; min-width: 0; padding-top: 8px; border-top: 1px solid rgb(var(--ink) / 0.1); }
  .mini-title { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; padding: 0; background: none; color: var(--text); font-size: 12.5px; text-align: left; }
  .mini-title:hover { background: none; text-decoration: underline; text-decoration-color: rgb(var(--ink) / 0.35); }
  .error { color: var(--red); font-size: 11px; }

  /* Volume: a speaker at the transport's right; its pop-up covers the row (the controls fade under it) and pops out
     from the speaker with the island's bubbly spring. */
  .transport { position: relative; }
  .speaker { position: absolute; right: 0; top: 50%; translate: 0 -50%; color: var(--muted); }
  .speaker:hover { color: var(--text); }
  .transport :global(.controls), .speaker { transition: opacity 140ms ease-out; }
  .vol-open :global(.controls), .vol-open .speaker { opacity: 0; visibility: hidden; }
  .volume {
    position: absolute; inset: 0 0 0 0; z-index: 1; display: flex; align-items: center; gap: 8px; padding: 0 12px 0 3px;
    border-radius: 20px; background: rgb(255 255 255 / 0.09); box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.1);
    transform-origin: calc(100% - 18px) 50%; animation: vol-pop 420ms var(--spring-pop);
  }
  @keyframes vol-pop { from { opacity: 0; transform: scale(0.3, 0.7); } }
  .volume input {
    flex: 1; min-width: 0; height: 22px; margin: 0; padding: 0; border: 0; border-radius: 0; background: none; appearance: none; cursor: pointer;
  }
  .volume input::-webkit-slider-runnable-track {
    height: 4px; border-radius: 2px; background: linear-gradient(to right, rgb(255 255 255 / 0.9) var(--v), rgb(255 255 255 / 0.18) var(--v));
  }
  .volume input.muted::-webkit-slider-runnable-track { background: linear-gradient(to right, rgb(255 255 255 / 0.35) var(--v), rgb(255 255 255 / 0.14) var(--v)); }
  .volume input::-webkit-slider-thumb {
    appearance: none; width: 14px; height: 14px; margin-top: -5px; border-radius: 50%; background: #fff; box-shadow: 0 1px 4px rgb(0 0 0 / 0.45);
    transition: transform 120ms ease-out;
  }
  .volume input:hover::-webkit-slider-thumb { transform: scale(1.15); }
  .volume input:focus-visible { outline: none; }
  .volume input:focus-visible::-webkit-slider-thumb { outline: 2px solid var(--focus); outline-offset: 2px; }
  .pct { flex: none; display: flex; gap: 4px; max-width: 40%; font-size: 11.5px; color: var(--muted); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .who { min-width: 0; max-width: 72px; }

  /* A hidden window: nothing moves, except the warm-up's one unseen open (it must draw what a real open draws).
     Reduced motion: a plain fade, no spring, no stagger, no drift. */
  :global(:root[data-hidden]) header:not(.warm) :is(.island, .grow, .buttons, .inner, .full, .glass) { transition: none; }
  :global(:root[data-hidden]) header:not(.warm) .glass::after { transition: none; }
  :global(:root[data-hidden]) header:not(.warm) :is(.glass i, .art, .pop, .rise, .volume) { animation: none; }
  @media (prefers-reduced-motion: reduce) {
    .island, .island.open, .island.down, .grow, .down .grow, .buttons, .down .buttons { transition: none; }
    .glass i, .art, .down .pop, .down .rise, .volume { animation: none; }
  }
</style>
