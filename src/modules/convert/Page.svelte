<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { emitTo } from '@tauri-apps/api/event';
  import { tick } from 'svelte';
  import { jump } from '../../About.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import { applySuggestion, convert, nextPlaceholder, sameDraft, suggest, usage, type Conversion } from './convert';

  interface Entry { id: number; expr: string; result: string; copy: string; at: number; uses: number }

  let q = $state('');
  let sel = $state({ start: 0, end: 0 }); // the input's selection, kept in sync for the suggestions
  let now = $state(Date.now());
  let copied = $state(false);
  let error = $state('');
  let input = $state<HTMLInputElement>();
  let history = $state<Entry[]>([]);
  let active = $state(0); // highlighted suggestion
  let dismissed = $state(false); // Esc closed the list until the next edit
  let focused = $state(false);
  let overflow = $state(false); // text wider than the input: no ghost text
  let confirmClear = $state(false);

  const result = $derived(convert(q, now));
  const freq = $derived(usage(history));
  const sug = $derived(suggest(q, sel.start, sel.end, freq));
  const open = $derived(focused && !dismissed && sug.items.length > 0);
  // Inline completion of the highlighted suggestion, when typing at the end.
  const ghost = $derived.by(() => {
    const it = open ? sug.items[active] : undefined;
    if (!it || overflow || !sug.partial || sel.start !== sel.end || sel.start !== q.length) return '';
    return it.insert.toLowerCase().startsWith(sug.partial.toLowerCase()) ? it.insert.slice(sug.partial.length).trimEnd() : '';
  });
  // Back to the top suggestion when the list itself changes (not on every caret sync).
  const listKey = $derived(`${sug.from}|${sug.items.map((i) => i.insert).join('\n')}`);
  $effect(() => {
    void listKey;
    active = 0;
  });

  const loadHistory = async () => {
    try {
      history = await invoke<Entry[]>('convert_history');
    } catch (err) {
      error = `Couldn't load the history: ${err}`;
    }
  };

  $effect(() => {
    input?.focus();
    loadHistory();
    // "now in tokyo" stays current while the page is open and the window shown.
    return ticker(() => (now = Date.now()), 15_000);
  });

  // History (CV-4). `draft`: the last record of the conversion being edited. While `created` (an auto-record made that
  // row), a later record of the same draft replaces it ("10 km to m" then "10 km to mi" keeps only the last). A copy
  // keeps the entry for good. The same expression is never auto-recorded twice in a row ("now in tokyo" ticks).
  let draft: { id: number; created: boolean; expr: string } | null = null;
  async function record(expr: string, r: Conversion, auto: boolean) {
    if (draft?.expr === expr && (auto || draft.created)) {
      if (!auto) draft = { ...draft, created: false }; // already the newest entry: keep it
      return;
    }
    const replace = draft?.created && sameDraft(draft.expr, expr) ? draft.id : null;
    try {
      const rec = await invoke<{ id: number; created: boolean }>('convert_record', { expr, result: r.display, copy: r.copy, replace });
      draft = { id: rec.id, created: auto && rec.created, expr };
      await loadHistory();
    } catch (err) {
      error = `Couldn't save to history: ${err}`;
    }
  }
  // A valid result left unchanged for 2 s is recorded.
  $effect(() => {
    const [expr, r] = [q.trim(), result];
    if (!expr) draft = null;
    if (!r) return;
    const t = setTimeout(() => record(expr, r, true), 2000);
    return () => clearTimeout(t);
  });

  async function copy() {
    const [expr, r] = [q.trim(), result];
    if (!r) return;
    try {
      await navigator.clipboard.writeText(r.copy);
      copied = true;
      error = '';
      setTimeout(() => (copied = false), 1200);
    } catch (err) {
      error = `Couldn't copy: ${err}`;
      return;
    }
    record(expr, r, false);
  }

  function sync() {
    if (!input) return;
    sel = { start: input.selectionStart ?? 0, end: input.selectionEnd ?? 0 };
    overflow = input.scrollWidth > input.clientWidth;
  }
  async function setText(text: string, start = text.length, end = start) {
    q = text;
    sel = { start, end };
    dismissed = false;
    await tick();
    input?.focus();
    input?.setSelectionRange(start, end);
    sync();
  }
  function accept(i = active) {
    const it = sug.items[i];
    if (!it) return;
    const r = applySuggestion(q, sug, it.insert);
    setText(r.text, r.start, r.end);
  }

  function onkeydown(e: KeyboardEvent) {
    const n = sug.items.length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      if (!n) return;
      e.preventDefault();
      if (!open) dismissed = false;
      else active = (active + (e.key === 'ArrowDown' ? 1 : n - 1)) % n;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (open && !e.shiftKey) accept();
      else copy();
    } else if (e.key === 'Tab' && !e.shiftKey && !e.ctrlKey && !e.altKey) {
      const p = open ? null : nextPlaceholder(q, sel.end);
      if (open) accept();
      else if (p) setText(q, p.start, p.end);
      else return;
      e.preventDefault();
    } else if (e.key === 'Escape' && open) {
      e.preventDefault();
      e.stopPropagation();
      dismissed = true;
    }
  }

  function loadEntry(h: Entry) {
    draft = { id: h.id, created: false, expr: h.expr }; // looking at it isn't a new run
    setText(h.expr);
  }
  async function copyEntry(h: Entry) {
    // Kept for good before any await, so an auto-record firing meanwhile can't replace the row being copied.
    if (draft?.id === h.id) draft = { ...draft, created: false };
    try {
      await navigator.clipboard.writeText(h.copy);
      await invoke('convert_record', { expr: h.expr, result: h.result, copy: h.copy, replace: null }); // re-run: to the top
      await loadHistory();
    } catch (err) {
      error = `Couldn't copy: ${err}`;
    }
  }
  async function remove(h: Entry) {
    if (draft?.id === h.id) draft = null;
    await invoke('convert_delete', { id: h.id }).catch((err) => (error = String(err)));
    loadHistory();
  }
  async function clear() {
    if (!confirmClear) {
      confirmClear = true;
      setTimeout(() => (confirmClear = false), 3000);
      return;
    }
    confirmClear = false;
    draft = null;
    await invoke('convert_clear').catch((err) => (error = String(err)));
    loadHistory();
  }
  function reference() {
    jump.to = 'reference';
    emitTo('main', 'navigate', 'about');
  }
</script>

<div class="page">
  <div class="head">
    <h2>Convert</h2>
    <button class="ref" onclick={reference}><Icon name="book" /> Reference</button>
  </div>
  <div class="field">
    <div class="ghost" aria-hidden="true"><span class="typed">{q}</span>{ghost}</div>
    <input
      bind:this={input}
      bind:value={q}
      spellcheck="false"
      autocomplete="off"
      placeholder="10 km to mi · 72f in c · 14:30 paris to tokyo"
      role="combobox"
      aria-label="Conversion"
      aria-expanded={open}
      aria-controls="convert-suggestions"
      aria-autocomplete="both"
      aria-activedescendant={open ? `convert-opt-${active}` : undefined}
      oninput={() => ((dismissed = false), sync())}
      onkeyup={sync}
      onclick={sync}
      onselect={sync}
      onfocus={() => ((focused = true), sync())}
      onblur={() => (focused = false)}
      {onkeydown}
    />
    <!-- Keyboard: the combobox input drives the list (aria-activedescendant); options take mouse clicks only. -->
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <ul id="convert-suggestions" role="listbox" aria-label="Suggestions" class="pop" hidden={!open}>
      {#each sug.items as it, i (it.kind + it.insert)}
        <li
          id="convert-opt-{i}"
          role="option"
          aria-selected={i === active}
          class:on={i === active}
          onmousedown={(e) => e.preventDefault()}
          onmousemove={() => (active = i)}
          onclick={() => accept(i)}
        >
          <span class="label">{it.label}</span><span class="muted">{it.detail}</span>
        </li>
      {/each}
    </ul>
  </div>
  <div class="result" aria-live="polite">
    {#if result}
      <span class="glyph"><Icon name="convert" /></span>
      <span class="value">= {result.display}</span>
      <button class="copy" title="Copy {result.copy}" onclick={copy}><Icon name="copy" /> {copied ? 'Copied' : 'Copy'}</button>
    {:else}
      <span class="muted">{q.trim() ? "Can't read that yet. Pick a suggestion, or see the Reference." : 'Type a conversion. Enter copies the result.'}</span>
    {/if}
  </div>
  {#if error}<div class="error">{error}</div>{/if}
  <div class="hist-head">
    <h3>History</h3>
    {#if history.length}
      <button class="clear" onclick={clear}>{confirmClear ? 'Click again to clear all' : 'Clear all'}</button>
    {/if}
  </div>
  {#if history.length}
    <ul class="history">
      {#each history as h (h.id)}
        <li>
          <button class="load" title="Load {h.expr}" onclick={() => loadEntry(h)}>
            <span class="expr ellipsis">{h.expr}</span>
            <span class="res ellipsis">= {h.result}</span>
            <span class="muted when">{relTime(h.at, now)}</span>
          </button>
          <button class="icon" title="Copy {h.copy}" aria-label="Copy {h.copy}" onclick={() => copyEntry(h)}><Icon name="copy" /></button>
          <button class="icon" title="Delete" aria-label="Delete {h.expr}" onclick={() => remove(h)}><Icon name="x" /></button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="muted empty">Conversions you copy or keep on screen for a moment show up here.</p>
  {/if}
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 20px 24px; display: flex; flex-direction: column; gap: 10px; max-width: 620px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h2 { margin: 0; font-size: 16px; }
  h3 { margin: 0; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .ref, .clear { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: 12px; }
  .ref:hover, .clear:hover { color: var(--text); }
  .field { position: relative; }
  input { position: relative; width: 100%; font-size: 15px; padding: 9px 12px; background: transparent; }
  /* Under the transparent input: the typed text (invisible) then the ghost completion, same metrics as the input. */
  .ghost {
    position: absolute; inset: 0; padding: 9px 13px; font-size: 15px; white-space: pre; overflow: hidden;
    color: var(--muted); pointer-events: none; background: var(--card); border-radius: 8px; display: flex; align-items: center;
  }
  .typed { color: transparent; }
  .pop {
    position: absolute; top: calc(100% + 4px); left: 0; right: 0; z-index: 5; margin: 0; padding: 4px; list-style: none;
    background: var(--popup); border: 1px solid var(--border); border-radius: 8px; box-shadow: 0 8px 24px rgb(0 0 0 / 0.35);
  }
  .pop li { display: flex; justify-content: space-between; gap: 12px; padding: 5px 9px; border-radius: 6px; cursor: pointer; }
  .pop li.on { background: var(--card-sel); }
  .pop .label { font-weight: 600; white-space: pre; }
  .pop .muted { font-size: 12px; text-align: right; }
  .result {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 48px;
    padding: 8px 10px 8px 14px;
    background: var(--card);
    box-shadow: inset 0 0 0 1px var(--edge);
    border-radius: 8px;
  }
  .glyph { display: flex; color: var(--green); }
  .value { flex: 1; font-size: 18px; font-weight: 600; font-variant-numeric: tabular-nums; }
  .copy { display: flex; align-items: center; gap: 6px; background: var(--card-sel); border: 1px solid var(--border); padding: 5px 12px; }
  .hist-head { display: flex; align-items: center; justify-content: space-between; margin-top: 8px; }
  .history { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 2px; }
  .history li { display: flex; align-items: center; gap: 2px; border-radius: 6px; }
  .history li:hover { background: var(--card); }
  .load { flex: 1; min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto; gap: 10px; text-align: left; padding: 5px 8px; }
  .load:hover { background: none; }
  .res { font-weight: 600; font-variant-numeric: tabular-nums; }
  .when { font-size: 11.5px; }
  .icon { display: flex; color: var(--muted); padding: 5px; }
  .icon:hover { color: var(--text); }
  .empty { margin: 0; font-size: 12px; }
  .error { color: var(--red); font-size: 12px; }
</style>
