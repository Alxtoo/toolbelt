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
  import { applySuggestion, convert, looksLikeConversion, nextPlaceholder, suggest, usage, type Conversion } from './modules/convert/convert';
  import { recorder, type Entry } from './modules/convert/history';

  let query = $state('');
  let input = $state<HTMLInputElement>();
  let settings = $state<Settings | null>(null);
  const on = (id: string) => enabled(settings, id);
  // Header customisation (Settings → Flyout): a button shows when its module is on and it isn't switched off.
  const btn = (id: string) => settings?.flyout_buttons?.[id] ?? true;
  const size = $derived(settings?.flyout_icon_size ?? 20);
  // Replays the list slide-in once per open.
  let opening = $state(false);
  let openTimer: number | undefined;

  // Conversions in the search (CV-1, CV-3, CV-4): when the text starts like one (a number, a time, "now"), the Convert
  // page's suggestions show as a compact row under the box (Tab inserts the first, a click any); ↑/↓/Enter stay with
  // the clip list. A copied result goes to the convert history like a copy on the Convert page.
  let caret = $state({ start: 0, end: 0 });
  let history = $state<Entry[]>([]);
  const freq = $derived(usage(history));
  const conv = $derived(on('convert') ? convert(query) : null);
  const sug = $derived(on('convert') && looksLikeConversion(query) ? suggest(query, caret.start, caret.end, freq) : null);
  const chips = $derived(sug?.items.slice(0, 4) ?? []);
  const rec = recorder((a) => invoke('convert_record', a));
  const loadHistory = async () => (history = await invoke<Entry[]>('convert_history').catch(() => history));
  const syncCaret = () => input && (caret = { start: input.selectionStart ?? 0, end: input.selectionEnd ?? 0 });
  async function setText(text: string, start: number, end: number) {
    query = text;
    caret = { start, end };
    await tick();
    input?.focus();
    input?.setSelectionRange(start, end);
  }
  function accept(i = 0) {
    const it = chips[i];
    if (sug && it) {
      const r = applySuggestion(query, sug, it.insert);
      setText(r.text, r.start, r.end);
    }
  }
  function onsearchkey(e: KeyboardEvent) {
    if (e.key !== 'Tab' || e.shiftKey || e.ctrlKey || e.altKey || !sug) return;
    const p = chips.length ? null : nextPlaceholder(query, caret.end);
    if (chips.length) accept();
    else if (p) setText(query, p.start, p.end);
    else return;
    e.preventDefault();
  }
  async function copied(c: Conversion) {
    try {
      if (await rec.record(query.trim(), c, false)) loadHistory();
    } catch (err) {
      console.error('convert history:', err);
    }
  }

  onMount(() => {
    const loadSettings = async () => {
      applyLook((settings = await invoke<Settings>('get_settings')));
      if (on('convert')) loadHistory();
    };
    loadSettings();
    const unSettings = listen<Settings>('settings-changed', (e) => (settings = e.payload)); // the same data get_settings gives
    const un = listen('flyout-shown', async () => {
      loadSettings();
      rec.forget(); // a new search
      input?.focus();
      input?.select();
      opening = false;
      await tick();
      requestAnimationFrame(() => (opening = true));
      clearTimeout(openTimer);
      openTimer = window.setTimeout(() => (opening = false), 300);
    });
    return () => [un, unSettings].forEach((u) => u.then((f) => f()));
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
  <!-- --hb: the header's button squares and the island's height, from the icon size (16/20/24 -> 26/30/34). -->
  <header style:--hb="{size + 10}px">
    <span class="logo"><Mark /></span>
    <Island show={on} {size} />
    {#if on('ocr') && btn('ocr')}<button title="Copy text from screen" aria-label="Copy text from screen" onclick={() => invoke('ocr_start')}><Icon name="scan-text" {size} /></button>{/if}
    {#if on('colors') && btn('colors')}<button title="Pick a color" aria-label="Pick a color" onclick={() => invoke('color_start')}><Icon name="pipette" {size} /></button>{/if}
    {#if on('awake') && btn('awake')}<AwakeToggle {size} />{/if}
    {#if btn('settings')}<button title="Settings" aria-label="Settings" onclick={() => invoke('open_main', { view: 'settings' })}><Icon name="gear" {size} /></button>{/if}
    {#if btn('open')}<button title="Open Toolbelt" aria-label="Open Toolbelt" onclick={() => invoke('open_main', { view: null })}><Icon name="open" {size} /></button>{/if}
  </header>
  <!-- Layout A: now playing, then code | timer tiles, then the clipboard list filling the rest. -->
  {#if on('media') && (settings?.flyout_media ?? true)}<MediaCard />{/if}
  {#if on('mail') || on('timers')}
    <div class="tiles">
      {#if on('mail')}<MailCard />{/if}
      {#if on('timers')}<TimersCard />{/if}
    </div>
  {/if}
  {#if on('clipboard')}
    <input bind:this={input} bind:value={query} class="search" placeholder="Search clipboard…" spellcheck="false" aria-label="Search clipboard"
      oninput={syncCaret} onkeyup={syncCaret} onclick={syncCaret} onselect={syncCaret} onkeydown={onsearchkey} />
    {#if chips.length}
      <div class="chips" role="group" aria-label="Conversion suggestions (Tab inserts the first)">
        {#each chips as it, i (it.kind + it.insert)}
          <button tabindex="-1" title={it.detail ? `${it.label} · ${it.detail}` : it.label} onmousedown={(e) => e.preventDefault()} onclick={() => accept(i)}>
            <span class="ellipsis">{it.label}</span>{#if i === 0}<kbd>Tab</kbd>{/if}
          </button>
        {/each}
      </div>
    {/if}
    <ClipboardCard {query} {conv} onconvcopy={copied} />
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
  /* Icon buttons: square, the icon centred, as tall as the island; never squeezed (the island's room shrinks instead). */
  header > :global(button) { flex: none; display: flex; align-items: center; justify-content: center; width: var(--hb); height: var(--hb); padding: 0; }
  .logo { color: var(--text); display: flex; flex: none; }
  .tiles { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: 6px; margin: 0 8px 6px; flex-shrink: 0; }
  .search { margin: 2px 8px 6px; padding: 5px 10px; background: var(--bg); flex-shrink: 0; }
  /* Focused at every open, so no focus ring: a faint inner edge instead (keyboard focus never leaves it unmarked). */
  .search:focus, .search:focus-visible { outline: none; border-color: var(--border); box-shadow: inset 0 0 0 1px rgb(var(--ink) / 0.1); }
  .chips { display: flex; gap: 4px; margin: -2px 8px 6px; flex-shrink: 0; overflow: hidden; }
  .chips button {
    display: flex; align-items: center; gap: 6px; min-width: 0; padding: 2px 8px; font-size: 12px; white-space: pre;
    background: var(--card); box-shadow: inset 0 0 0 1px var(--edge); color: var(--text);
  }
  .chips button:hover { background: var(--card-hover); }
  kbd { font: 10px inherit; color: var(--muted); border: 1px solid var(--border); border-radius: 4px; padding: 0 3px; }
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
  }
</style>
