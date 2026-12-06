<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import Mark from './lib/Mark.svelte';
  import { enabled, type Settings as S } from './lib/types';
  import { modules } from './modules';
  import Overview from './Overview.svelte';
  import Settings from './Settings.svelte';

  let view = $state('overview');
  let settings = $state<S | null>(null);
  const active = $derived(modules.filter((m) => m.Page && enabled(settings, m.id)));
  const page = $derived(active.find((m) => m.id === view));

  onMount(() => {
    const load = async () => (settings = await invoke<S>('get_settings'));
    load();
    const un = listen<string>('navigate', (e) => {
      view = e.payload;
      load();
    });
    return () => un.then((f) => f());
  });
</script>

<div class="shell">
  <nav>
    <div class="brand"><span class="logo"><Mark /></span><span class="title">TOOLBELT</span></div>
    <button class:active={view === 'overview'} onclick={() => (view = 'overview')}><Icon name="overview" /> Overview</button>
    {#each active as m (m.id)}
      <button class:active={view === m.id} onclick={() => (view = m.id)}><Icon name={m.icon} /> {m.name}</button>
    {/each}
    <span class="spacer"></span>
    <button class:active={view === 'settings'} onclick={() => (view = 'settings')}><Icon name="gear" /> Settings</button>
  </nav>
  <main>
    {#if view === 'settings'}
      <Settings onsaved={(s) => (settings = s)} />
    {:else if view === 'overview'}
      <Overview {settings} />
    {:else if page?.Page}
      <page.Page />
    {:else}
      <div class="empty muted">Module disabled. Enable it in Settings.</div>
    {/if}
  </main>
</div>

<style>
  .shell { height: 100%; display: grid; grid-template-columns: 150px 1fr; background: var(--bg); }
  nav { display: flex; flex-direction: column; gap: 2px; padding: 10px 8px; background: var(--panel); border-right: 1px solid var(--border); }
  .brand { display: flex; align-items: center; gap: 8px; padding: 2px 6px 10px; }
  .logo { color: var(--text); display: flex; }
  .title { font-weight: 700; letter-spacing: 0.14em; font-size: 11px; }
  nav button { display: flex; align-items: center; gap: 8px; padding: 6px 9px; border-radius: 7px; color: var(--muted); text-align: left; }
  nav button:hover { color: var(--text); }
  nav button.active { background: var(--card-sel); color: var(--text); }
  .spacer { flex: 1; }
  main { min-width: 0; min-height: 0; overflow-y: auto; }
  .empty { padding: 40px; text-align: center; }
</style>
