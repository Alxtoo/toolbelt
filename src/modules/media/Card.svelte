<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { ticker } from '../timers/types';
  import Progress from './Progress.svelte';
  import { control, track, type Control, type NowPlaying } from './types';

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
  <div class="card surface" class:big>
    {#if big && !session}<h3 class="heading">Now playing</h3>{/if}
    <div class="row">
      <div class="art">
        {#if np.cover}<img class="glow" src={np.cover} alt="" />{/if}
        <div class="cover">
          {#if np.cover}<img src={np.cover} alt="" />{:else}<Icon name="music" size={big ? 32 : 22} />{/if}
        </div>
      </div>
      <div class="info">
        <span class="title ellipsis" title={np.title}>{np.title || np.app}</span>
        {#if big}
          <span class="sub ellipsis">{[np.artist, np.album].filter(Boolean).join(' · ')}</span>
          <span class="sub ellipsis">{np.app}</span>
        {:else}
          <span class="sub ellipsis">{sub}</span>
        {/if}
        {#if np.timeline}<Progress {np} {now} onerror={(e) => (error = e)} />{/if}
        {#if big}{@render controls()}{/if}
      </div>
    </div>
    {#if !big}{@render controls()}{/if}
    {#if error}<div class="error">{error}</div>{/if}
  </div>
{:else if big}
  <div class="card surface big">
    <h3 class="heading">Now playing</h3>
    <div class="row muted"><div class="cover"><Icon name="music" size={32} /></div>Nothing playing</div>
  </div>
{/if}

{#snippet controls()}
  {#if np}
    <div class="controls">
      <button title="Previous" aria-label="Previous" disabled={!np.can_prev} onclick={() => run('media_prev')}><Icon name="prev" size={big ? 16 : 20} /></button>
      <button title={np.playing ? 'Pause' : 'Play'} aria-label={np.playing ? 'Pause' : 'Play'} disabled={!np.can_play_pause} onclick={() => run('media_play_pause')}><Icon name={np.playing ? 'pause' : 'play'} size={big ? 16 : 20} /></button>
      <button title="Next" aria-label="Next" disabled={!np.can_next} onclick={() => run('media_next')}><Icon name="next" size={big ? 16 : 20} /></button>
    </div>
  {/if}
{/snippet}

<style>
  .card { position: relative; flex-shrink: 0; margin: 0 8px 6px; padding: 8px 12px; }
  .card.big { margin: 0; padding: 12px; }
  h3 { margin: 0 0 8px; }
  .row { display: flex; align-items: center; gap: 12px; }
  .art { position: relative; flex: none; }
  /* Bold: the cover's own colors, blurred, glow under it. */
  .glow {
    position: absolute; inset: 6px 4px 0; width: calc(100% - 8px); height: calc(100% - 6px);
    filter: blur(14px) saturate(1.8); opacity: var(--cover-glow); pointer-events: none;
  }
  .cover {
    position: relative;
    width: 56px; height: 56px; flex: none; border-radius: var(--r-md); overflow: hidden;
    display: grid; place-items: center; background: var(--card-sel); color: var(--muted);
  }
  .big .cover { width: 88px; height: 88px; border-radius: var(--r-lg); }
  .cover img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .title { font-weight: 600; }
  .big .title { font-size: var(--fs-lg); }
  .sub { color: var(--muted); font-size: var(--fs-sm); }
  .controls { display: flex; justify-content: center; gap: 4px; margin-top: 6px; }
  .big .controls { justify-content: flex-start; margin-top: 8px; }
  /* Filled transport buttons (the primary-button fill). */
  .controls button { width: 28px; height: var(--h-sm); display: grid; place-items: center; padding: 0; background: var(--card-sel); }
  .card:not(.big) .controls button { width: 36px; height: 30px; }
  .controls button:hover:not(:disabled) { background: color-mix(in srgb, var(--card-sel), rgb(var(--ink)) 7%); }
  .error { margin-top: 4px; }
</style>
