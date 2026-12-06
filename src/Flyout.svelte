<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import Mark from './lib/Mark.svelte';
  import { enabled, type Settings } from './lib/types';
  import AwakeToggle from './modules/awake/Toggle.svelte';
  import ClipboardCard from './modules/clipboard/Card.svelte';
  import MailCard from './modules/mail/Card.svelte';
  import MediaCard from './modules/media/Card.svelte';
  import TimersCard from './modules/timers/Card.svelte';
  import { convert } from './modules/convert/convert';

  let query = $state('');
  let input = $state<HTMLInputElement>();
  let settings = $state<Settings | null>(null);
  const on = (id: string) => enabled(settings, id);

  onMount(() => {
    const loadSettings = async () => (settings = await invoke<Settings>('get_settings'));
    loadSettings();
    const un = listen('flyout-shown', () => {
      loadSettings();
      input?.focus();
      input?.select();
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

<div class="panel">
  <header>
    <span class="logo"><Mark /></span>
    <span class="title">TOOLBELT</span>
    <span class="spacer"></span>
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
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 12px;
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
  .title { font-weight: 700; letter-spacing: 0.14em; font-size: 11px; color: var(--text); }
  .spacer { flex: 1; }
  .tiles { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: 6px; margin: 0 8px 6px; flex-shrink: 0; }
  .search { margin: 2px 8px 6px; padding: 5px 10px; background: var(--bg); flex-shrink: 0; }
</style>
