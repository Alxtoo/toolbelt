<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import Icon from './lib/Icon.svelte';
  import { enabled, type Settings } from './lib/types';
  import AwakeToggle from './modules/awake/Toggle.svelte';
  import ClipboardRecent from './modules/clipboard/Recent.svelte';
  import MailCard from './modules/mail/Card.svelte';
  import MediaCard from './modules/media/Card.svelte';
  import ScratchCard from './modules/scratch/Card.svelte';
  import TimersCard from './modules/timers/Card.svelte';

  let { settings }: { settings: Settings | null } = $props();
  const on = (id: string) => enabled(settings, id);
</script>

<!-- Two-column grid that flows: add a future card anywhere in the list and it takes the next cell. -->
<div class="grid">
  {#if on('awake') || on('ocr') || on('colors')}
    <div class="tools">
      {#if on('awake')}<AwakeToggle label />{/if}
      {#if on('ocr')}<button onclick={() => invoke('ocr_start')}><Icon name="scan-text" /> Copy text from screen</button>{/if}
      {#if on('colors')}<button onclick={() => invoke('color_start')}><Icon name="pipette" /> Pick a color</button>{/if}
    </div>
  {/if}
  {#if on('media')}<MediaCard big />{/if}
  {#if on('mail')}<MailCard big />{/if}
  {#if on('timers')}<TimersCard big />{/if}
  {#if on('scratch')}<ScratchCard />{/if}
  {#if on('clipboard')}<ClipboardRecent />{/if}
</div>

<style>
  .grid {
    height: 100%;
    overflow-y: auto;
    padding: 14px;
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
    align-content: start;
    gap: 10px;
  }
  .tools { grid-column: 1 / -1; display: flex; gap: 8px; }
  .tools button { display: flex; align-items: center; gap: 6px; padding: 5px 10px; background: var(--card); color: var(--muted); }
  .tools button:hover { color: var(--text); }
</style>
