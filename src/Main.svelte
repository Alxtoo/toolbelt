<script lang="ts">
  import { invoke } from './lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, type ComponentProps } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import TitleBar from './lib/TitleBar.svelte';
  import { load, save } from './lib/persist';
  import { showTab } from './lib/settingsTab.svelte';
  import { enabled, type Settings as S } from './lib/types';
  import { modules } from './modules';
  import { wanted } from './modules/scratch/wanted.svelte';
  import Overview from './Overview.svelte';
  import Settings from './Settings.svelte';
  import About from './About.svelte';

  let view = $state('overview');
  let settings = $state<S | null>(null);
  let collapsed = $state(load('nav.collapsed', false)); // icon-only rail
  $effect(() => save('nav.collapsed', collapsed));
  const active = $derived(modules.filter((m) => m.Page && enabled(settings, m.id)));
  const page = $derived(active.find((m) => m.id === view));

  onMount(() => {
    const load = async () => (settings = await invoke<S>('get_settings'));
    load();
    const uns = [
      listen<string>('navigate', (e) => {
        // "settings:<tab>" opens that Settings sub-section, "scratch:<id>" that note ("scratch": the scratchpad).
        const [v, sub] = e.payload.split(':');
        if (v === 'scratch') wanted.note = { id: sub ? Number(sub) : null };
        else if (sub) showTab(sub);
        view = v;
        load();
      }),
      listen<S>('settings-changed', (e) => (settings = e.payload)), // e.g. the Overview's layout, saved from Overview
    ];
    return () => uns.forEach((u) => u.then((f) => f()));
  });
</script>

{#snippet item(id: string, icon: ComponentProps<typeof Icon>['name'], name: string)}
  <button class:active={view === id} onclick={() => (view = id)} title={collapsed ? name : undefined} aria-label={collapsed ? name : undefined}
    aria-current={view === id ? 'page' : undefined}><Icon name={icon} size={20} /><span class="label">{name}</span></button>
{/snippet}

<div class="window">
<TitleBar page={view === 'overview' ? 'Overview' : view === 'settings' ? 'Settings' : view === 'about' ? 'About' : page?.name} />
<div class="shell" class:collapsed>
  <nav>
    {@render item('overview', 'overview', 'Overview')}
    {#each active as m (m.id)}
      {@render item(m.id, m.icon, m.name)}
    {/each}
    <span class="spacer"></span>
    {@render item('about', 'info', 'About')}
    {@render item('settings', 'gear', 'Settings')}
    <button class="toggle" onclick={() => (collapsed = !collapsed)} title={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
      aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} aria-expanded={!collapsed}>
      <Icon name={collapsed ? 'nav-open' : 'nav-close'} size={20} /><span class="label">Collapse</span>
    </button>
  </nav>
  <main>
    {#if view === 'settings'}
      <Settings />
    {:else if view === 'about'}
      <About {settings} go={(v) => (view = v)} />
    {:else if view === 'overview'}
      <Overview {settings} />
    {:else if page?.Page}
      <page.Page />
    {:else}
      <div class="empty muted">Module disabled. Enable it in Settings.</div>
    {/if}
  </main>
</div>
</div>

<style>
  .window { height: 100%; display: flex; flex-direction: column; background: var(--tint), var(--bg); }
  .shell { flex: 1; min-height: 0; display: grid; grid-template-columns: 150px minmax(0, 1fr); border-top: 1px solid var(--border); }
  .shell.collapsed { grid-template-columns: calc(36px + 2 * 8px + 1px) minmax(0, 1fr); } /* square 36 px rows, padding, border */
  /* min-height 0: in a short window (400 px, every module on) the rows shrink toward 28 px instead of pushing Settings
     and Collapse out of sight; below that the rail scrolls. */
  nav { display: flex; flex-direction: column; gap: 2px; padding: 10px 8px; background: var(--rail); border-right: 1px solid var(--border); min-height: 0; overflow-y: auto; scrollbar-width: none; }
  nav button { display: flex; align-items: center; gap: 10px; height: 36px; min-height: 28px; padding: 0 8px; border-radius: var(--r-md); color: var(--muted); text-align: left; white-space: nowrap; }
  .collapsed nav { padding: 10px 8px; }
  .collapsed .label { display: none; }
  .collapsed nav button { justify-content: center; padding: 0; }
  .toggle { margin-top: 4px; }
  nav button:hover { color: var(--text); }
  nav button.active { background: var(--card-sel); color: var(--text); }
  .spacer { flex: 1; }
  main { min-width: 0; min-height: 0; overflow-y: auto; }
  .empty { padding: 40px; text-align: center; }
</style>
