<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Beam from '../../lib/Beam.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import { copy, live, remaining, stateLabel, status, type MailStatus } from './types';

  let s = $state<MailStatus | null>(null);
  let now = $state(Date.now());

  // Only the latest request may land: an older, slower answer never overwrites a newer one.
  let seq = 0;
  const load = async () => {
    const n = ++seq;
    const r = await status();
    if (n === seq) s = r;
  };

  onMount(() => {
    const un = listen('mail-changed', load);
    // Snapshot only once the listener is in place, so no change can fall in between.
    un.finally(load);
    const stop = ticker(() => (now = Date.now()));
    return () => (un.then((f) => f()), stop());
  });
</script>

{#if s}
  <div class="page">
    <div class="conn surface" class:ok={s.state === 'connected'} class:err={s.state === 'error'}>
      <Icon name="shield-check" />
      {#if s.configured}
        <span class="ellipsis" class:shimmer={s.state === 'connecting'}>{s.email} · {stateLabel[s.state]}{s.state === 'connected' ? ` · ${s.read} new email${s.read === 1 ? '' : 's'} read` : ''}{s.error_message ? ` — ${s.error_message}` : ''}</span>
      {:else}
        <span class="ellipsis">{s.error_message || 'Gmail is not set up.'}</span>
      {/if}
      <span class="grow"></span>
      <button class="btn small" onclick={() => invoke('open_main', { view: 'settings:gmail' })}>Settings</button>
    </div>
    <p class="hint">Codes from new mail are copied automatically and kept in memory for 10 minutes. They are never saved.</p>

    <h3 class="heading">This session</h3>
    {#each s.codes as c (c.at)}
      {@const on = live(c, now)}
      <div class="row surface" class:live={on}>
        {#if on}<Beam />{/if}
        <Icon name="key-round" />
        <span class="code">{on ? c.code : '••••••'}</span>
        <span class="label ellipsis">{c.sender}</span>
        <span class="muted" title={new Date(c.at).toLocaleString()}>{on ? `${Math.ceil(remaining(c, now) * 10)} min left` : 'Expired'} · {relTime(c.at, now)}</span>
        {#if on}
          <button class="icon-btn small" title="Copy" aria-label="Copy code from {c.sender}" onclick={() => copy(c)}><Icon name="copy" /></button>
        {/if}
      </div>
    {:else}
      <div class="empty muted">No codes yet</div>
    {/each}
  </div>
{/if}

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 4px; max-width: 720px; }
  .conn { display: flex; align-items: center; gap: 8px; padding: 8px 12px; border-radius: var(--r-md); color: var(--muted); }
  .conn.ok :global(svg) { color: var(--green); }
  .conn.err, .conn.err :global(svg) { color: var(--red); }
  .grow { flex: 1; }
  .hint { margin: 6px 2px 0; }
  h3 { margin: 16px 0 4px; }
  .row { position: relative; display: flex; align-items: center; gap: 8px; flex-shrink: 0; padding: 8px 12px; border-radius: var(--r-md); color: var(--muted); }
  .row:hover { background: var(--card-hover); }
  .live :global(svg) { color: var(--green); }
  .code { font: 600 var(--fs-lg) ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 0.06em; min-width: 96px; user-select: none; }
  .live .code { color: var(--text); }
  .label { flex: 1; min-width: 0; }
  .empty { padding: 12px 16px; }
</style>
