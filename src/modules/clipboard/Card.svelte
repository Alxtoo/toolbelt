<script lang="ts">
  // The list under the flyout's search box: the clips and, above them, what the text can start or find (FL-3; the rules
  // are in lib/commandbar.ts). One selection for all of it.
  import { MIN_CHARS, enterGuard, leaveButton, matchTools, newest, ownKey, repick, rowsFor, selected, shown, timerText, type Found, type Row, type TimerPreview, type Tool } from '../../lib/commandbar';
  import { edges } from '../../lib/edges';
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick, untrack } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import type { Conversion } from '../convert/convert';
  import { generations } from './generation';
  import Thumb from './Thumb.svelte';
  import { kindLabel, title, type Clip } from './types';

  // conv: the search text read as a conversion; shown as row 0. onconvcopy: it was copied. on: that module is enabled.
  let { query = $bindable(), conv = null, onconvcopy, on }: {
    query: string; conv?: Conversion | null; onconvcopy?: (c: Conversion) => void; on: (module: string) => boolean;
  } = $props();
  let loaded = $state.raw<Row[]>([]);
  const rows = $derived<Row[]>(conv ? [{ key: 'conv', kind: 'conv', conv }, ...loaded] : loaded);
  let picked = $state<string | null>(null); // the row the user moved to; null: the preselected one
  const sel = $derived(selected(rows, picked));
  let now = $state(Date.now());
  let list: HTMLDivElement;
  let copied = $state(false);
  let awake = $state(false);
  let failed = $state<{ key: string; error: string } | null>(null); // shown on its row until the next action or search
  let done = $state(''); // what a command just did, shown until the next search or a moment later
  let doneTimer: number | undefined;
  let session = 0; // this flyout opening (flyout-shown): clip_paste only pastes into its target
  let busy = false; // a row is running: Enter again doesn't run it twice
  const guard = enterGuard(); // a second press meant for a command must not paste the first clip

  // The keys act on the current search's rows only (generation.ts). All groups come in one answer: none lands late.
  const results = generations<Row[]>((next, first) => {
    const before = rows;
    loaded = shown(next, picked); // the pick of now, not of when it was asked
    picked = repick(before, rows, picked, first);
    now = Date.now();
    if (first) reveal(true); // the first clip can be under many other rows
  });
  const one = newest();
  const NOTHING: Found = { snippets: [], notes: [] };
  /** The other groups never cost the clips: one that fails is left out. */
  const optional = <T,>(p: Promise<T>, none: T) => p.catch((err) => (console.error('search:', err), none));
  function ask() {
    const q = query;
    return one(async () => {
      const [clips, timer, found] = await Promise.all([
        invoke<Clip[]>('clip_list', { query: q, filter: 'recent' }),
        q.trim() && on('timers') ? optional(invoke<TimerPreview | null>('timer_preview', { input: q }), null) : null,
        q.trim().length >= MIN_CHARS ? optional(invoke<Found>('flyout_search', { query: q }), NOTHING) : NOTHING,
      ]);
      return rowsFor(q, timer, matchTools(q, on), found, clips);
    });
  }
  function search() {
    picked = null;
    failed = null;
    if (query) done = '';
    results.load(ask, true);
  }

  $effect(() => {
    query;
    untrack(search);
  });

  onMount(() => {
    invoke<boolean>('awake_get').then((v) => (awake = v));
    const uns = [
      listen('clips-changed', () => results.load(ask, false)),
      listen<boolean>('awake-changed', (e) => (awake = e.payload)),
      listen<number>('flyout-shown', (e) => {
        session = e.payload;
        done = '';
        search();
      }),
    ];
    // R2-04: the flyout may have opened before the listener above was registered. Sessions only grow, so the larger of
    // the answer and any event since is the current one (0: none open).
    Promise.all(uns)
      .then(() => invoke<number>('paste_session'))
      .then((s) => (session = Math.max(session, s)))
      .catch(() => {});
    return () => uns.forEach((u) => u.then((f) => f()));
  });

  function move(d: number) {
    if (!results.ready() || !rows.length) return;
    picked = rows[Math.max(0, Math.min(rows.length - 1, sel + d))].key;
    reveal();
  }
  async function reveal(top = false) {
    await tick();
    if (top && list) list.scrollTop = 0;
    list?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }

  // A paste before the session lookup above returned asks for it itself instead of sending 0 (rejected silently).
  // `plain`: its text only (CB-11); one that has none, or can't be read, says so on its row.
  async function paste(cmd: 'clip_paste' | 'snippet_paste', args: { id: number; plain?: boolean }) {
    session ||= await invoke<number>('paste_session');
    await invoke(cmd, { ...args, session });
  }
  const del = (c: Clip) => results.ready() && invoke('clip_delete', { id: c.id });
  const pin = (c: Clip) => invoke('clip_pin', { id: c.id, pinned: !c.pinned });

  // The mouse, like the keys, acts on the current search's rows only; the conversion is always the current text's.
  const click = (r: Row) => (r.kind === 'conv' ? copyConv() : results.ready() && (picked = r.key));
  const dblclick = (r: Row, plain: boolean) => r.kind !== 'conv' && results.ready() && !guard.extra(query) && run(r, plain);

  async function copyConv() {
    if (!conv) return;
    const c = conv;
    await navigator.clipboard.writeText(c.copy); // a normal copy: it lands in the history like any other
    onconvcopy?.(c);
    copied = true;
    setTimeout(() => (copied = false), 1200);
  }

  /** Runs a tool; returns what to say about it. */
  async function start(t: Tool): Promise<string> {
    if (t.page) return (await invoke('open_main', { view: t.id }), '');
    if (t.id !== 'awake') return (await invoke(t.id === 'ocr' ? 'ocr_start' : 'color_start'), '');
    const to = !awake; // what its row says
    await invoke('awake_set', { on: to });
    return to ? 'Keep awake is on' : 'Keep awake is off';
  }

  /** Enter or a double click on a row. What is found (clips, snippets, notes) leaves the search as it is; a command empties it. */
  async function run(r: Row, plain = false) {
    if (r.kind === 'conv') return copyConv();
    if (busy) return;
    busy = true;
    failed = null;
    try {
      if (r.kind === 'clip') await paste('clip_paste', { id: r.clip.id, plain });
      else if (r.kind === 'snippet') await paste('snippet_paste', { id: r.snippet.id });
      else if (r.kind === 'note') await invoke('open_main', { view: r.note.id === null ? 'scratch' : `scratch:${r.note.id}` });
      else {
        const from = query;
        let said: string;
        if (r.kind === 'timer') {
          await invoke('timer_add', { input: r.input });
          said = `${r.timer.kind === 'timer' ? 'Timer started' : 'Alarm set'} · ${timerText(r.timer)}`;
        } else said = await start(r.tool);
        if (query !== from) return; // already typing something else
        query = '';
        guard.emptied();
        done = said;
        clearTimeout(doneTimer);
        doneTimer = window.setTimeout(() => (done = ''), 2500);
      }
    } catch (err) {
      failed = { key: r.key, error: String(err) };
    } finally {
      busy = false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (ownKey(e.target, e.key)) return; // Enter on Snooze, Dismiss, the header…
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') leaveButton(e.target);
    const r = results.ready() ? rows[sel] : undefined;
    const c = r?.kind === 'clip' ? r.clip : undefined;
    if (e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowUp') move(-1);
    else if (e.key === 'Enter') {
      const plain = e.shiftKey;
      // Held down (repeat): once is enough. Decided now, never when a waiting Enter runs.
      if (!e.repeat && !guard.extra(query)) {
        if (conv && !results.ready()) copyConv();
        else results.whenReady(() => rows[sel] && run(rows[sel], plain));
      }
    }
    else if (e.key === 'Delete' && c) del(c);
    else if (e.key.toLowerCase() === 'p' && e.ctrlKey && c) pin(c);
    else return;
    e.preventDefault();
  }

  /** A row's icon, first line and second line (what Enter does); clips draw their own. */
  function look(r: Exclude<Row, { kind: 'clip' }>) {
    switch (r.kind) {
      case 'conv': return { icon: 'convert', text: `= ${r.conv.display}`, meta: copied ? 'Copied' : 'Conversion · Enter to copy' } as const;
      case 'timer': return r.timer.kind === 'timer'
        ? { icon: 'clock', text: `Start timer · ${timerText(r.timer)}`, meta: 'Timer · Enter to start' } as const
        : { icon: 'alarm', text: `Set alarm · ${timerText(r.timer)}`, meta: 'Alarm · Enter to set' } as const;
      case 'tool': return { icon: r.tool.icon, text: r.tool.name, meta: r.tool.page ? 'Page · Enter to open'
        : r.tool.id === 'awake' ? (awake ? 'On · Enter to turn off' : 'Off · Enter to turn on') : 'Tool · Enter to start' } as const;
      case 'snippet': return { icon: 'text', text: r.snippet.name, meta: `Snippet · Enter to paste · ${r.snippet.preview}` } as const;
      case 'note': return { icon: r.note.id === null ? 'notebook' : 'note', text: r.note.title, meta: `Note · Enter to open · ${r.note.excerpt}` } as const;
    }
  }
</script>

<svelte:window {onkeydown} />

{#if done}
  <div class="item done" role="status">
    <span class="glyph"><Icon name="check" size={20} /></span>
    <span class="body"><span class="text ellipsis">{done}</span></span>
  </div>
{/if}
<div class="list" bind:this={list} use:edges role="listbox" aria-label="Results">
  {#each rows as r, i (r.key)}
    <div
      class="item"
      class:conv={r.kind === 'conv'}
      class:sel={i === sel}
      role="option"
      tabindex="-1"
      aria-selected={i === sel}
      onclick={() => click(r)}
      ondblclick={(e) => dblclick(r, e.shiftKey)}
      onkeydown={() => {}}
    >
      {#if r.kind === 'clip'}
        {@const c = r.clip}
        <Thumb clip={c} big />
        <span class="body">
          <span class="text ellipsis">{title(c) || '(empty)'}</span>
          {#if failed?.key === r.key}{@render oops(failed.error)}
          {:else if c.found}<span class="meta muted ellipsis" title={c.found}>Text in image: {c.found}</span>
          {:else}<span class="meta muted">{kindLabel[c.kind]} · {relTime(c.created_at, now)}</span>{/if}
        </span>
        {#if c.pinned}<span class="pin" title="Pinned"><Icon name="pin" /></span>{/if}
        <button class="icon-btn small danger del" title="Delete" aria-label="Delete" onclick={(e) => (e.stopPropagation(), del(c))}><Icon name="x" /></button>
      {:else}
        {@const l = look(r)}
        <span class="glyph"><Icon name={l.icon} size={20} /></span>
        <span class="body">
          <span class="text ellipsis">{l.text}</span>
          {#if failed?.key === r.key}{@render oops(failed.error)}
          {:else}<span class="meta muted ellipsis">{l.meta}</span>{/if}
        </span>
      {/if}
    </div>
  {:else}
    <div class="empty muted">{query ? 'No matches' : 'Copy something to start'}</div>
  {/each}
</div>

{#snippet oops(error: string)}<span class="meta err ellipsis" role="alert" title={error}>{error}</span>{/snippet}

<style>
  /* scroll-padding: the selected row stays clear of the blurred edges (.edge). */
  .list { flex: 1; min-height: 0; overflow-y: auto; scroll-padding-block: 26px; padding: 0 8px 8px; display: flex; flex-direction: column; gap: 4px; }
  .item {
    display: flex; align-items: center; gap: 10px; flex-shrink: 0; padding: 6px 8px;
    background: var(--card); box-shadow: inset 0 0 0 1px var(--edge); border-radius: var(--r-md); cursor: default; transition: background var(--fast);
  }
  /* Selection is the background only; the green glyph marks the conversion result (state), never the selected row. */
  .conv .glyph, .done .glyph { color: var(--green); }
  .done { margin: 0 8px 4px; min-height: 46px; }
  .conv .text { font-weight: 600; }
  .item:hover { background: var(--card-hover); }
  .item.sel { background: var(--card-sel); }
  .glyph { color: var(--muted); display: flex; flex: none; justify-content: center; width: 40px; }
  .body { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .text { line-height: 1.35; }
  .meta { font-size: var(--fs-xs); }
  .pin { color: var(--amber); display: flex; }
  .del { opacity: 0; }
  .item:hover .del, .item.sel .del, .del:focus-visible { opacity: 1; }
  .empty { padding: 24px; text-align: center; }
</style>
