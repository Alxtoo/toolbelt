<script lang="ts">
  // Keep-awake toggle (flyout header icon, or with `label` on the Overview). Synced through `awake-changed`.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';

  let { label = false, size }: { label?: boolean; size?: number } = $props();
  let on = $state(false);

  onMount(() => {
    invoke<boolean>('awake_get').then((v) => (on = v));
    const un = listen<boolean>('awake-changed', (e) => (on = e.payload));
    return () => un.then((f) => f());
  });
</script>

<button class="awake" class:on class:label title={on ? 'Keeping awake: click to allow sleep' : 'Keep awake'} aria-label="Keep awake"
  aria-pressed={on} onclick={() => invoke('awake_set', { on: !on })}>
  <Icon name="coffee" {size} />{#if label}<span>{on ? 'Keeping awake' : 'Keep awake'}</span>{/if}
</button>

<style>
  .awake { display: flex; align-items: center; gap: 6px; }
  .awake.on { color: var(--amber); }
  .label { padding: 5px 10px; background: var(--card); color: var(--muted); }
  .label:hover { color: var(--text); }
  .label.on { color: var(--amber); }
</style>
