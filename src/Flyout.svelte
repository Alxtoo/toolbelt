<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import Island from './lib/Island.svelte';
  import Mark from './lib/Mark.svelte';
  import { applyLook, enabled, type Settings } from './lib/types';
  import AwakeToggle from './modules/awake/Toggle.svelte';
  import ClipboardCard from './modules/clipboard/Card.svelte';
  import MailCard from './modules/mail/Card.svelte';
  import MediaCard from './modules/media/Card.svelte';
  import TimersCard from './modules/timers/Card.svelte';
  import { convert } from './modules/convert/convert';

  let query = $state('');
  let input = $state<HTMLInputElement>();
  let settings = $state<Settings | null>(null);
  let islandOpen = $state(false);
  const on = (id: string) => enabled(settings, id);
  // Replays the list slide-in once per open.
  let opening = $state(false);
  let openTimer: number | undefined;

  onMount(() => {
    const loadSettings = async () => applyLook((settings = await invoke<Settings>('get_settings')));
    loadSettings();
    const un = listen('flyout-shown', async () => {
      loadSettings();
      input?.focus();
      input?.select();
      opening = false;
      await tick();
      requestAnimationFrame(() => (opening = true));
      clearTimeout(openTimer);
      openTimer = window.setTimeout(() => (opening = false), 300);
    });
    return () => un.then((f) => f());
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      query = '';
      invoke('hide_flyout');
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="panel" class:opening>
  <header>
    <span class="logo"><Mark /></span>
    <span class="title" class:away={islandOpen}>TOOLBELT</span>
    <Island show={on} bind:open={islandOpen} />
    {#if on('ocr')}<button title="Copy text from screen" aria-label="Copy text from screen" onclick={() => invoke('ocr_start')}><Icon name="scan-text" /></button>{/if}
    {#if on('colors')}<button title="Pick a color" aria-label="Pick a color" onclick={() => invoke('color_start')}><Icon name="pipette" /></button>{/if}
    {#if on('awake')}<AwakeToggle />{/if}
    <button title="Settings" aria-label="Settings" onclick={() => invoke('open_main', { view: 'settings' })}><Icon name="gear" /></button>
    <button title="Open Toolbelt" aria-label="Open Toolbelt" onclick={() => invoke('open_main', { view: null })}><Icon name="open" /></button>
  </header>
  <!-- Layout A: now playing, then code | timer tiles, then the clipboard list filling the rest. -->
  {#if on('media')}<MediaCard />{/if}
  {#if on('mail') || on('timers')}
    <div class="tiles">
      {#if on('mail')}<MailCard />{/if}
      {#if on('timers')}<TimersCard />{/if}
    </div>
  {/if}
  {#if on('clipboard')}
    <input bind:this={input} bind:value={query} class="search" placeholder="Search clipboard…" spellcheck="false" aria-label="Search clipboard" />
    <ClipboardCard {query} conv={on('convert') ? convert(query) : null} />
  {/if}
</div>

<style>
  .panel {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--tint), var(--panel);
    border: 1px solid var(--border);
    border-radius: 8px; /* = Windows 11's rounded window corners, which clip the Acrylic backdrop */
    overflow: hidden;
    animation: in 110ms ease-out;
  }
  @keyframes in {
    from { opacity: 0; transform: translateY(6px); }
  }
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 8px 6px 12px;
    color: var(--muted);
  }
  .logo { color: var(--text); display: flex; }
  .title { font-weight: 700; letter-spacing: 0.14em; font-size: 11px; color: var(--text); white-space: nowrap; overflow: hidden; max-width: 80px; transition: max-width 300ms ease, opacity 200ms; }
  .title.away { max-width: 0; opacity: 0; } /* room for the open island */
  :global(:root[data-hidden]) .title { transition: none; }
  .tiles { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: 6px; margin: 0 8px 6px; flex-shrink: 0; }
  .search { margin: 2px 8px 6px; padding: 5px 10px; background: var(--bg); flex-shrink: 0; }
  /* On open, the first clip rows slide in: ≤ 200 ms in all. */
  .opening :global(.list > :nth-child(-n + 6)) { animation: slide 120ms ease-out both; }
  .opening :global(.list > :nth-child(2)) { animation-delay: 15ms; }
  .opening :global(.list > :nth-child(3)) { animation-delay: 30ms; }
  .opening :global(.list > :nth-child(4)) { animation-delay: 45ms; }
  .opening :global(.list > :nth-child(5)) { animation-delay: 60ms; }
  .opening :global(.list > :nth-child(6)) { animation-delay: 75ms; }
  @keyframes slide {
    from { opacity: 0; transform: translateY(5px); }
  }
  @media (prefers-reduced-motion: reduce) {
    .panel, .opening :global(.list > *) { animation: none; }
    .title { transition: none; }
  }
</style>
