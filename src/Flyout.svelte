<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import FlyoutLayout from './lib/FlyoutLayout.svelte';
  import Island from './lib/Island.svelte';
  import { applyLook, enabled, HEADER_BUTTONS, headerButton, type FlyoutField, type Settings } from './lib/types';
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
  // Header customisation (Settings → Flyout, or the Edit sheet here): a button shows when its module is on and it isn't
  // switched off.
  const btn = (id: string) => headerButton(settings, id);
  const size = $derived(settings?.flyout_icon_size ?? 20);
  const mediaCard = $derived(on('media') && (settings?.flyout_media ?? false));

  // Edit sheet: the header options, saved at once through the flyout's own narrow command (flyout_layout_save: the
  // flyout can't call save_settings). The change shows at once; a refused one is put back.
  let editing = $state(false);
  let layoutErr = $state('');
  const ARG = {
    flyout_buttons: 'buttons', flyout_icon_size: 'iconSize', flyout_media: 'media', island_style: 'style', island_stars: 'stars', island_motion: 'motion', island_glow: 'glow',
  } as const satisfies Record<FlyoutField, string>;
  async function setLayout<F extends FlyoutField>(field: F, value: Settings[F]) {
    if (!settings) return;
    const before = $state.snapshot(settings[field]);
    settings = { ...settings, [field]: value };
    // Rust refuses ids it doesn't know: drop any a hand-edited config.toml may hold.
    const arg = field === 'flyout_buttons' ? Object.fromEntries(Object.entries(value as Record<string, boolean>).filter(([k]) => HEADER_BUTTONS.some(([id]) => id === k))) : value;
    try {
      settings = await invoke<Settings>('flyout_layout_save', { [ARG[field]]: arg });
      layoutErr = '';
    } catch (err) {
      if (settings) settings = { ...settings, [field]: before };
      layoutErr = String(err);
    }
  }
  async function closeEdit() {
    editing = false;
    layoutErr = '';
    await tick();
    input?.focus();
  }
  // Keys in the sheet (arrows in the size group, Enter, Delete) stay away from the clip list's window shortcuts; Esc
  // still reaches the window handler, which closes the sheet.
  const sheetKeys = (e: KeyboardEvent) => void (e.key !== 'Escape' && e.stopPropagation());
  const focusFirst = (el: HTMLElement) => void el.querySelector<HTMLElement>('input:not(:disabled)')?.focus();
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
      editing = false;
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
    if (e.key === 'Escape' && editing) {
      e.preventDefault();
      closeEdit();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      query = '';
      invoke('hide_flyout');
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="panel" class:opening>
  <!-- The header (the island at its left, its expanded card under it), then the edit sheet, the "Now playing" card if
       on, the code | timer tiles and the clipboard list filling the rest. -->
  <Island show={on} {size} {mediaCard} look={settings}>
    {#if on('ocr') && btn('ocr')}<button title="Copy text from screen" aria-label="Copy text from screen" onclick={() => invoke('ocr_start')}><Icon name="scan-text" {size} /></button>{/if}
    {#if on('colors') && btn('colors')}<button title="Pick a color" aria-label="Pick a color" onclick={() => invoke('color_start')}><Icon name="pipette" {size} /></button>{/if}
    {#if on('awake') && btn('awake')}<AwakeToggle {size} />{/if}
    {#if btn('settings')}<button title="Settings" aria-label="Settings" onclick={() => invoke('open_main', { view: 'settings' })}><Icon name="gear" {size} /></button>{/if}
    {#if btn('edit')}<button title="Edit flyout" aria-label="Edit flyout" aria-pressed={editing} class:on={editing} onclick={() => (editing ? closeEdit() : (editing = true))}><Icon name="customize" {size} /></button>{/if}
    {#if btn('open')}<button title="Open Toolbelt" aria-label="Open Toolbelt" onclick={() => invoke('open_main', { view: null })}><Icon name="open" {size} /></button>{/if}
  </Island>
  {#if editing && settings}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (keydown only keeps keys from the clip list) -->
    <section class="sheet" aria-label="Edit flyout" onkeydown={sheetKeys} use:focusFirst>
      <div class="sheet-head">
        <b>Edit flyout</b>
        <button class="done" onclick={closeEdit}>Done</button>
      </div>
      <FlyoutLayout s={settings} set={setLayout} inFlyout />
      {#if layoutErr}<p class="err" role="alert">{layoutErr}</p>{/if}
    </section>
  {/if}
  {#if mediaCard}<MediaCard />{/if}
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
  .on { color: var(--text); background: var(--card-sel); }
  .sheet {
    flex-shrink: 0; display: flex; flex-direction: column; gap: 8px; margin: 0 8px 6px; padding: 10px 12px 12px;
    background: var(--card); box-shadow: inset 0 0 0 1px var(--edge); border-radius: 9px; animation: sheet 160ms ease-out;
  }
  @keyframes sheet {
    from { opacity: 0; transform: translateY(-4px); }
  }
  .sheet-head { display: flex; align-items: center; justify-content: space-between; }
  .sheet-head b { font-weight: 600; }
  .done { padding: 3px 12px; background: var(--card-sel); }
  .err { margin: 0; color: var(--red); font-size: 12px; }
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
    .panel, .sheet, .opening :global(.list > *) { animation: none; }
  }
</style>
