<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { ticker } from '../timers/types';
  import { control, progress, track, type Control, type NowPlaying } from './types';

  // big: the Overview's "Now playing" (larger cover, album line, stays visible when nothing plays).
  // session: show this session (Media page list) instead of following the current one; controls target it.
  let { big = false, session }: { big?: boolean; session?: NowPlaying } = $props();
  let current = $state<NowPlaying | null>(null);
  const np = $derived(session ?? current);
  let error = $state('');
  let now = $state(Date.now());

  onMount(() => {
    if (!session) return track((v) => ((current = v), (error = ''), (now = Date.now())));
  });
  $effect(() => {
    if (session) now = Date.now(); // a fresh report: restart the extrapolation from it
  });

  // Extrapolate the position once a second, only while something plays and the window is visible.
  $effect(() => {
    if (np?.playing && np.timeline) return ticker(() => (now = Date.now()));
  });

  const run = (cmd: Control) => control(cmd, session?.id).then(() => (error = ''), (e) => (error = String(e)));
  const sub = $derived(np ? [np.artist, np.title ? np.app : ''].filter(Boolean).join(' · ') : '');
</script>

{#if np}
  <div class="card" class:big class:playing={np.playing}>
    {#if big && !session}<h3>Now playing</h3>{/if}
    <div class="row">
      <div class="cover">
        {#if np.cover}<img src={np.cover} alt="" />{:else}<Icon name="music" size={big ? 32 : 22} />{/if}
      </div>
      <div class="info">
        <span class="title ellipsis" title={np.title}>{np.title || np.app}</span>
        {#if big}
          <span class="sub ellipsis">{[np.artist, np.album].filter(Boolean).join(' · ')}</span>
          <span class="sub ellipsis">{np.app}</span>
        {:else}
          <span class="sub ellipsis">{sub}</span>
        {/if}
        {#if np.timeline}
          <div class="bar"><span style:width="{progress(np.timeline, np.playing, now) * 100}%"></span></div>
        {/if}
        {#if big}{@render controls()}{/if}
      </div>
    </div>
    {#if !big}{@render controls()}{/if}
    {#if error}<div class="error">{error}</div>{/if}
  </div>
{:else if big}
  <div class="card big">
    <h3>Now playing</h3>
    <div class="row muted"><div class="cover"><Icon name="music" size={32} /></div>Nothing playing</div>
  </div>
{/if}

{#snippet controls()}
  {#if np}
    <div class="controls">
      <button title="Previous" aria-label="Previous" disabled={!np.can_prev} onclick={() => run('media_prev')}><Icon name="prev" /></button>
      <button title={np.playing ? 'Pause' : 'Play'} aria-label={np.playing ? 'Pause' : 'Play'} disabled={!np.can_play_pause} onclick={() => run('media_play_pause')}><Icon name={np.playing ? 'pause' : 'play'} /></button>
      <button title="Next" aria-label="Next" disabled={!np.can_next} onclick={() => run('media_next')}><Icon name="next" /></button>
    </div>
  {/if}
{/snippet}

<style>
  .card {
    position: relative;
    flex-shrink: 0;
    margin: 0 8px 6px;
    padding: 8px 10px 8px 13px;
    background: var(--card);
    border-radius: 9px;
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
  .card.playing::before { background: var(--green); }
  .card.big { margin: 0; padding: 10px 12px 12px 15px; }
  h3 { margin: 0 0 8px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .row { display: flex; align-items: center; gap: 10px; }
  .cover {
    width: 56px; height: 56px; flex: none; border-radius: 7px; overflow: hidden;
    display: grid; place-items: center; background: var(--card-sel); color: var(--muted);
  }
  .big .cover { width: 88px; height: 88px; border-radius: 9px; }
  .cover img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .title { font-weight: 600; }
  .big .title { font-size: 15px; }
  .sub { color: var(--muted); font-size: 12px; }
  .bar { height: 3px; border-radius: 2px; background: var(--card-sel); margin-top: 7px; overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--green); transition: width 1s linear; }
  .controls { display: flex; justify-content: center; gap: 4px; margin-top: 6px; }
  .big .controls { justify-content: flex-start; margin-top: 8px; }
  .controls button { width: 28px; height: 26px; display: grid; place-items: center; padding: 0; background: var(--card-sel); }
  .controls button:hover:not(:disabled) { filter: brightness(1.3); }
  .controls button:disabled { opacity: 0.35; }
  .error { color: var(--red); font-size: 11px; margin-top: 4px; }
</style>
