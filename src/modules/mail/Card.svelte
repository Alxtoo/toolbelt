<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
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
  <div class="card" class:big class:live={!!latest} class:error>
    <div class="head">
      <span class="label ellipsis">{big ? 'Latest code' : latest ? `Code · ${latest.sender}` : 'Codes'}</span>
      {#if latest}
        <button class="tool" title="Copy" aria-label="Copy code" onclick={() => copy(latest)}><Icon name="copy" /></button>
      {/if}
    </div>
    {#if latest}
      <span class="code">{latest.code}</span>
      {#if big}<span class="meta ellipsis">{latest.sender} · {Math.ceil(remaining(latest, now) * 10)} min left</span>{/if}
      <div class="bar"><span style:width="{remaining(latest, now) * 100}%"></span></div>
    {:else if error || !s.configured}
      <span class="msg ellipsis" title={s.error_message}>{error ? s.error_message || 'Gmail connection error' : 'Gmail not set up'}</span>
      <button class="link" onclick={() => invoke('open_main', { view: 'settings' })}>Open settings</button>
    {:else}
      <span class="none">No code</span>
      <span class="meta ellipsis">{s.state === 'connected' ? 'Waiting for mail' : s.state === 'connecting' ? 'Connecting…' : 'Gmail codes off'}</span>
    {/if}
  </div>
{/if}

<style>
  .card {
    position: relative;
    min-width: 0;
    padding: 6px 8px 8px 13px;
    background: var(--card);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 2px;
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
  .card.live::before { background: var(--green); }
  .card.error::before { background: var(--red); }
  .card.big { padding: 10px 12px 12px 15px; }
  .head { display: flex; align-items: center; gap: 4px; min-height: 22px; }
  .label { flex: 1; min-width: 0; color: var(--muted); font-size: 12px; }
  .big .label { font-size: 10.5px; letter-spacing: 0.12em; text-transform: uppercase; }
  .big .head { min-height: 16px; margin-bottom: 4px; }
  .code { font: 600 20px/1.2 ui-monospace, 'Cascadia Mono', Consolas, monospace; letter-spacing: 0.08em; user-select: none; } /* copy via the button: it keeps the code out of Win+V */
  .big .code { font-size: 26px; }
  .none { font-size: 16px; font-weight: 600; color: var(--muted); line-height: 1.5; }
  .meta { color: var(--muted); font-size: 11px; }
  .big .meta { font-size: 12px; }
  .bar { height: 3px; border-radius: 2px; background: var(--card-sel); margin-top: 4px; overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--green); transition: width 1s linear; }
  .msg { font-size: 12px; color: var(--muted); }
  .error .msg { color: var(--red); }
  .tool { padding: 3px; display: flex; color: var(--muted); }
  .tool:hover { color: var(--text); }
  .link { align-self: flex-start; font-size: 12px; padding: 1px 8px; margin-top: 2px; background: var(--card-sel); }
</style>
