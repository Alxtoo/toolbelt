<script module lang="ts">
  /** Section to scroll to when the page opens (the Convert page's Reference link sets it). */
  export const jump = { to: '' };
</script>

<script lang="ts">
  import { getVersion } from '@tauri-apps/api/app';
  import { invoke } from './lib/ipc';
  import { onMount } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import { showTab } from './lib/settingsTab.svelte';
  import { renderMarkdown } from './lib/markdown';
  import type { Settings } from './lib/types';
  import { unitTable, zoneAliasTable } from './modules/convert/convert';

  let { settings, go }: { settings: Settings | null; go: (view: string) => void } = $props();

  interface Release { tag: string; name: string; date: string; body: string; url: string; prerelease: boolean }
  let version = $state('');
  let releases = $state<Release[] | null>(null);
  let loading = $state(false);
  let error = $state('');

  // Reference: generated from the converter's own tables, so it can't drift from what parses.
  const table = unitTable();
  const zones = zoneAliasTable();

  const hotkeys = $derived([
    [settings?.hotkey, 'Open the panel'],
    [settings?.ocr_hotkey, 'Copy text from the screen'],
    [settings?.color_hotkey, 'Pick a color'],
    [settings?.quick_hotkey, 'Show recent copies at the mouse'],
  ] as const);
  const keys = [
    ['Clipboard', '↑ ↓ move · Enter paste (panel) or copy · Shift+Enter paste without formatting (panel) · Ctrl+P pin · Delete remove · Esc close'],
    ['Convert', '↑ ↓ pick a suggestion · Enter / Tab insert it · Enter copies the result · Shift+Enter always copies · Esc close the list'],
  ];

  async function loadLog() {
    loading = true;
    error = '';
    try {
      releases = await invoke<Release[]>('changelog');
    } catch (err) {
      error = String(err);
    } finally {
      loading = false;
    }
  }
  // Fetched when the page opens, unless update checks are off in Settings: then only on request.
  let asked = false;
  $effect(() => {
    if (settings && !asked) {
      asked = true;
      if (settings.check_updates) loadLog();
    }
  });

  onMount(() => {
    getVersion().then((v) => (version = v));
    if (jump.to) document.getElementById(jump.to)?.scrollIntoView();
    jump.to = '';
  });

  function toUpdates() {
    showTab('updates');
    go('settings');
  }

  // Release links open in the default browser; the WebView never follows them.
  function onLink(e: MouseEvent) {
    const a = (e.target as Element).closest('a');
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute('href');
    if (href) invoke('open_url', { url: href }).catch((err) => (error = String(err)));
  }
  const date = (iso: string) => (iso ? new Date(iso).toLocaleDateString() : '');
  const scrollTo = (id: string) => document.getElementById(id)?.scrollIntoView({ behavior: 'smooth' });
</script>

<div class="page">
  <h2>About Toolbelt</h2>
  <div class="ver">
    <span>Version <b>{version || '…'}</b></span>
    <button class="btn small" onclick={toUpdates}><Icon name="refresh" /> Settings → Updates</button>
  </div>
  <nav class="toc" aria-label="On this page">
    {#each [['changelog', 'Changelog'], ['hotkeys', 'Hotkeys'], ['reference', 'Converter reference']] as [id, name] (id)}
      <button class="btn small" onclick={() => scrollTo(id)}>{name}</button>
    {/each}
  </nav>

  <section id="changelog" class="surface" aria-busy={loading}>
    <h3 class="heading">Changelog</h3>
    {#if loading}
      {#each [0, 1, 2] as i (i)}<div class="shimmer ph" aria-hidden="true"></div>{/each}
      <span class="sr">Loading the changelog…</span>
    {:else if releases}
      {#if !releases.length}<p class="muted">No releases yet.</p>{/if}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (Enter on a link fires click) -->
      <div class="releases" onclick={onLink} onauxclick={onLink}>
        {#each releases as r, i (r.tag)}
          <details open={i === 0}>
            <summary>
              <b>{r.name}</b>
              {#if r.prerelease}<span class="tag">pre-release</span>{/if}
              <span class="muted">{date(r.date)}</span>
            </summary>
            <div class="md">
              <!-- Sanitized in renderMarkdown (src/lib/markdown.ts). -->
              {@html renderMarkdown(r.body)}
            </div>
            <!-- Rust keeps only https://github.com/ links here (empty otherwise). -->
            {#if r.url}<a class="gh" href={r.url}><Icon name="open" /> View on GitHub</a>{/if}
          </details>
        {/each}
      </div>
    {:else}
      <p class="muted">
        {#if settings && !settings.check_updates && !error}Update checks are off, so the changelog isn't fetched automatically.{/if}
      </p>
      <button class="btn small" onclick={loadLog} disabled={!settings}><Icon name="download" /> Load changelog</button>
    {/if}
    {#if error}<p class="error">{error}</p>{/if}
  </section>

  <section id="hotkeys" class="surface">
    <h3 class="heading">Hotkeys</h3>
    <table>
      <tbody>
        {#each hotkeys as [key, what] (what)}
          <tr><td><kbd>{key || '—'}</kbd></td><td>{what}</td></tr>
        {/each}
        {#each keys as [where, what] (where)}
          <tr><td class="muted">{where}</td><td>{what}</td></tr>
        {/each}
      </tbody>
    </table>
    <p class="muted note">Change the global hotkeys in Settings.</p>
  </section>

  <section id="reference" class="surface">
    <h3 class="heading">Converter reference</h3>
    <h4 class="heading">Syntax</h4>
    <ul class="syntax">
      <li><code>&lt;number&gt; &lt;unit&gt; to|in|into|as|= &lt;unit&gt;</code> <span class="muted">— case-insensitive; word units also take a plural s; <code>1,000</code> and <code>1_000</code> group digits</span></li>
      <li><code>&lt;time&gt; [&lt;zone&gt;] to|in|into &lt;zone&gt;</code> <span class="muted">— time is <code>14:30</code>, <code>9am</code>, <code>9:15pm</code>; no source zone = local</span></li>
      <li><code>now in &lt;zone&gt;</code>, <code>time in &lt;zone&gt;</code></li>
    </ul>
    <h4 class="heading">Units</h4>
    {#each table as cat (cat.dim)}
      <div class="cat">
        <span class="name">{cat.name}</span>
        <span class="units">
          {#each cat.units as u (u.sym)}<span class="u"><b>{u.sym}</b>{#if u.aliases.length}<span class="muted">{u.aliases.join(', ')}</span>{/if}</span>{/each}
        </span>
        {#if cat.units.length > 1}<code class="ex">1 {cat.units.at(-1)!.sym} to {cat.units[0].sym}</code>{/if}
      </div>
    {/each}
    <p class="muted note">Data: KB = 1000 B, KiB = 1024 B; bits are spelled out (<code>mbit</code>). Year = 365.25 days.</p>
    <h4 class="heading">Time zones</h4>
    <ul class="syntax">
      <li>City names from the IANA database (<code>paris</code>, <code>new york</code>, <code>sao paulo</code>) and IANA ids (<code>Europe/Paris</code>)</li>
      <li><code>UTC+2</code>, <code>GMT-5:30</code> (fixed offsets), <code>local</code> / <code>here</code></li>
      <li>Abbreviations map to a daylight-saving-aware zone: <code>CET</code> in July is Paris summer time</li>
    </ul>
    <div class="zones">
      {#each zones as z (z.tz)}<span class="u"><b>{z.tz}</b><span class="muted">{z.aliases.join(', ')}</span></span>{/each}
    </div>
    <p class="muted note">Works offline; no currencies.</p>
  </section>
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 20px 24px; display: flex; flex-direction: column; gap: 12px; max-width: 680px; }
  h3 { margin: 0 0 8px; }
  h4 { margin: 12px 0 4px; font-weight: 400; }
  section { padding: 12px 16px; font-size: var(--fs-sm); }
  .ver { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  .toc { display: flex; gap: 6px; flex-wrap: wrap; }
  .ph { height: 54px; border-radius: var(--r-sm); margin-bottom: 8px; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
  details { border-top: 1px solid var(--border); padding: 6px 0; }
  details:first-child { border-top: 0; }
  summary { display: flex; align-items: baseline; gap: 8px; cursor: pointer; padding: 2px 0; }
  .tag { font-size: var(--fs-xs); color: var(--amber); }
  .md { line-height: 1.55; overflow-wrap: anywhere; }
  .md :global(:is(h1, h2, h3, h4, h5, h6)) { font-size: var(--fs-md); margin: 12px 0 4px; }
  .md :global(:is(ul, ol)) { margin: 4px 0; padding-left: 20px; }
  .md :global(p) { margin: 4px 0; }
  .md :global(pre) { overflow-x: auto; background: var(--bg); padding: 6px 8px; border-radius: var(--r-sm); }
  .md :global(blockquote) { margin: 4px 0; padding-left: 12px; border-left: 2px solid var(--border); color: var(--muted); }
  .md :global(a), .gh { color: var(--focus); }
  .md :global(a:not([href])) { color: inherit; } /* a link the sanitizer disarmed (not https) */
  .gh { display: inline-flex; align-items: center; gap: 4px; margin-top: 4px; font-size: var(--fs-xs); text-decoration: none; }
  .gh:hover { text-decoration: underline; }
  table { border-collapse: collapse; width: 100%; }
  td { padding: 4px 8px 4px 0; vertical-align: top; border-top: 1px solid var(--border); }
  tr:first-child td { border-top: 0; }
  td:first-child { white-space: nowrap; width: 1%; }
  kbd, code, .md :global(code) { font: var(--fs-xs) 'Cascadia Mono', Consolas, monospace; color: inherit; background: var(--bg); border: 0; padding: 1px 4px; border-radius: var(--r-xs); }
  .syntax { margin: 0; padding-left: 16px; line-height: 1.6; }
  .cat { display: grid; grid-template-columns: 82px 1fr auto; gap: 8px; align-items: start; padding: 4px 0; border-top: 1px solid var(--border); }
  .cat:first-of-type { border-top: 0; }
  .name { color: var(--muted); }
  .units, .zones { display: flex; flex-wrap: wrap; gap: 2px 12px; line-height: 1.5; }
  .u b { font-weight: 600; margin-right: 4px; }
  .ex { font-size: var(--fs-xs); color: var(--muted); white-space: nowrap; }
  .note { margin: 6px 0 2px; }
</style>
