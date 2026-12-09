<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Beam from '../../lib/Beam.svelte';
  import Digits from '../../lib/Digits.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { ticker } from '../timers/types';
  import { copy, live, remaining, status, type MailStatus } from './types';

  // big: the Overview's "Latest code"; otherwise the flyout tile.
  let { big = false }: { big?: boolean } = $props();
  let s = $state<MailStatus | null>(null);
  let now = $state(Date.now());

  const latest = $derived(s?.codes.find((c) => live(c, now)));
  const error = $derived(s?.state === 'error');

  // Only the latest request may land: an older, slower answer never overwrites a newer one.
  let seq = 0;
  const load = async () => {
    const n = ++seq;
    const r = await status();
    if (n === seq) s = r;
  };

  onMount(() => {
    const uns = [listen('mail-changed', load), listen('flyout-shown', load)];
    // Snapshot only once the listeners are in place, so no change can fall in between.
    Promise.allSettled(uns).then(load);
    // A code expiring between events greys out locally; the Rust side wipes it.
    const stop = ticker(() => (now = Date.now()));
    return () => (uns.forEach((u) => u.then((f) => f())), stop());
  });
</script>

{#if s}
  <div class="card" class:big class:error>
    {#if latest}<Beam />{/if}
    <div class="head">
      <span class="label ellipsis">{big ? 'Latest code' : latest ? `Code · ${latest.sender}` : 'Codes'}</span>
      {#if latest}
        <button class="tool" title="Copy" aria-label="Copy code" onclick={() => copy(latest)}><Icon name="copy" /></button>
      {/if}
    </div>
    {#if latest}
      <span class="code"><Digits text={latest.code} /></span>
      {#if big}<span class="meta ellipsis">{latest.sender} · {Math.ceil(remaining(latest, now) * 10)} min left</span>{/if}
      <div class="bar"><span style:width="{remaining(latest, now) * 100}%"></span></div>
    {:else if error || !s.configured}
      <span class="msg ellipsis" title={s.error_message}>{error ? s.error_message || 'Gmail connection error' : 'Gmail not set up'}</span>
      <button class="link" onclick={() => invoke('open_main', { view: 'settings:gmail' })}>Open settings</button>
    {:else}
      <span class="none">No code</span>
      <span class="meta ellipsis" class:shimmer={s.state === 'connecting'}>{s.state === 'connected' ? 'Waiting for mail' : s.state === 'connecting' ? 'Connecting…' : 'Gmail codes off'}</span>
    {/if}
  </div>
{/if}

<style>
  .card {
    position: relative;
    min-width: 0;
    padding: 6px 8px 8px 10px;
    background: var(--card);
    box-shadow: inset 0 0 0 1px var(--edge);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .card.big { padding: 10px 12px 12px; }
  .head { display: flex; align-items: center; gap: 4px; min-height: 22px; }
  .label { flex: 1; min-width: 0; color: var(--muted); font-size: 12px; }
  .big .label { font-size: 10.5px; letter-spacing: 0.12em; text-transform: uppercase; }
  .big .head { min-height: 16px; margin-bottom: 4px; }
  .code { font: 600 20px/1.2 ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 0.08em; user-select: none; } /* copy via the button: it keeps the code out of Win+V */
  .big .code { font-size: 26px; }
  .none { font-size: 16px; font-weight: 600; color: var(--muted); line-height: 1.5; }
  .meta { color: var(--muted); font-size: 11px; }
  .big .meta { font-size: 12px; }
  .bar { height: 3px; border-radius: 2px; background: var(--card-sel); margin-top: 4px; }
  .bar span { display: block; height: 100%; border-radius: 2px; background: var(--green); box-shadow: 0 0 6px color-mix(in srgb, var(--green) 35%, transparent); transition: width 1s linear; }
  .msg { font-size: 12px; color: var(--muted); }
  .error .msg { color: var(--red); }
  .tool { padding: 3px; display: flex; color: var(--muted); }
  .tool:hover { color: var(--text); }
  .link { align-self: flex-start; font-size: 12px; padding: 1px 8px; margin-top: 2px; background: var(--card-sel); }
</style>
