<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { track, type Control, type NowPlaying } from './types';

  let np = $state<NowPlaying | null>(null);
  let error = $state('');

  onMount(() => track((v) => ((np = v), (error = ''))));

  const run = (cmd: Control) => invoke(cmd).then(() => (error = ''), (e) => (error = String(e)));
</script>

<div class="page">
  <h3>Now playing</h3>
  {#if np}
    <div class="row" class:playing={np.playing}>
      <span class="bar"></span>
      <span class="glyph"><Icon name="music" size={28} /></span>
      <div class="info">
        <span class="title ellipsis" title={np.title}>{np.title || 'Unknown title'}</span>
        <span class="artist ellipsis">{np.artist || 'Unknown artist'}</span>
        <span class="app muted ellipsis">{np.app} · {np.playing ? 'Playing' : 'Paused'}</span>
      </div>
      <button class="tool" title="Previous" aria-label="Previous" disabled={!np.can_prev} onclick={() => run('media_prev')}><Icon name="prev" size={18} /></button>
      <button class="tool main" title={np.playing ? 'Pause' : 'Play'} aria-label={np.playing ? 'Pause' : 'Play'} disabled={!np.can_play_pause} onclick={() => run('media_play_pause')}><Icon name={np.playing ? 'pause' : 'play'} size={22} /></button>
      <button class="tool" title="Next" aria-label="Next" disabled={!np.can_next} onclick={() => run('media_next')}><Icon name="next" size={18} /></button>
    </div>
    {#if error}<div class="error">{error}</div>{/if}
  {:else}
    <div class="empty muted">Nothing playing</div>
  {/if}
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 4px; max-width: 720px; }
  h3 { margin: 0 0 4px; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .row { position: relative; display: flex; align-items: center; gap: 8px; padding: 14px 14px 14px 18px; background: var(--card); border-radius: 8px; }
  .bar { position: absolute; left: 0; top: 8px; bottom: 8px; width: 3px; border-radius: 2px; background: var(--grey); transition: background var(--fast); }
  .playing .bar { background: var(--green); }
  .glyph { display: flex; color: var(--muted); margin-right: 6px; }
  .playing .glyph { color: var(--green); }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .title { font-size: 17px; font-weight: 600; }
  .artist { font-size: 14px; }
  .app { font-size: 12px; }
  .tool { padding: 8px; display: flex; color: var(--muted); border-radius: 50%; }
  .tool.main { color: var(--text); background: var(--card-sel); }
  .tool:hover:not(:disabled) { color: var(--text); }
  .tool:disabled { opacity: 0.35; }
  .error { color: var(--red); font-size: 12px; padding: 4px 2px 0; }
  .empty { padding: 10px 14px; }
</style>
