<script lang="ts">
  // The Clipboard page's "Snippets" entry (CB-12): the list and the preview / editor columns of its grid.
  import { leaveButton, ownKey } from '../../lib/commandbar';
  import { edges } from '../../lib/edges';
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick, untrack } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import Splitter from '../../lib/Splitter.svelte';
  import { generations } from './generation';
  import { drafts, twoStep, type Draft } from './snippets';
  import type { Snippet } from './types';

  let { asideW = $bindable(), draft = $bindable() }: { asideW: number; draft: Draft | null } = $props();

  let query = $state('');
  let snippets = $state<Snippet[]>([]);
  let selId = $state<number | null>(null);
  let text = $state(''); // the selected snippet's whole text
  let confirmDel = $state<number | null>(null);
  let status = $state('');
  let error = $state('');
  let list: HTMLDivElement;
  let dragging = $state<number | null>(null);
  const sel = $derived(snippets.find((s) => s.id === selId) ?? null);
  const sorting = $derived(!query && snippets.length > 1); // the order only shows, and changes, without a search

  const ask = () => invoke<Snippet[]>('snippet_list', { query });
  const results = generations<Snippet[]>((l, first) => {
    snippets = l;
    if (first || !l.some((s) => s.id === selId)) selId = l[0]?.id ?? null;
  });
  const reload = () => results.load(ask, false);
  $effect(() => {
    query;
    untrack(() => results.load(ask, true));
  });
  onMount(() => {
    const un = listen('snippets-changed', reload);
    return () => un.then((f) => f());
  });

  // The preview. `sel` changes with every reload, so an edited text is read again.
  $effect(() => {
    const s = sel;
    let stale = false;
    text = s?.preview ?? '';
    if (s?.readable) invoke<string>('snippet_get', { id: s.id }).then((t) => !stale && (text = t), (e) => !stale && fail(e));
    return () => (stale = true);
  });

  const flash = (msg: string) => {
    status = msg;
    error = '';
    setTimeout(() => status === msg && (status = ''), 1500);
  };
  const fail = (e: unknown) => ((error = String(e)), (status = ''));

  const copy = (s: Snippet) => invoke('snippet_copy', { id: s.id }).then(() => flash('Copied'), fail);

  const writing = drafts(() => draft, (d) => ((draft = d), (error = '')));
  const add = () => writing.open({ id: null, name: '', text: '' });
  const edit = (s: Snippet) => writing.edit(s.id, s.name, () => invoke<string>('snippet_get', { id: s.id })).catch(fail);
  async function save() {
    try {
      const id = await writing.save(({ id, name, text }) => invoke<number>('snippet_save', { id, name, text }));
      if (id === null) return;
      query = '';
      flash('Saved');
      await tick(); // a cleared search starts first
      await reload();
      selId = id;
    } catch (e) {
      fail(e);
    }
  }

  const deletion = twoStep<number>((id) => (confirmDel = id));
  $effect(() => {
    selId;
    untrack(deletion.cancel);
  });
  async function del(s: Snippet, repeat = false) {
    if (deletion.press(s.id, repeat)) await invoke('snippet_delete', { id: s.id }).catch(fail);
  }

  // Drag to reorder (the grip, or its arrow keys): the rows follow at once, the order is saved on release.
  function shift(id: number, to: number) {
    const from = snippets.findIndex((s) => s.id === id);
    if (from < 0 || to < 0 || to >= snippets.length || to === from) return false;
    const next = [...snippets];
    next.splice(to, 0, ...next.splice(from, 1));
    snippets = next;
    return true;
  }
  const saveOrder = (id: number) => invoke('snippet_move', { id, to: snippets.findIndex((s) => s.id === id) }).catch((e) => (fail(e), reload()));
  function ondown(e: PointerEvent, id: number) {
    if (e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = id;
  }
  function onmove(e: PointerEvent) {
    if (dragging === null) return;
    const y = e.clientY - list.getBoundingClientRect().top + list.scrollTop;
    const rows = [...list.querySelectorAll<HTMLElement>('.row')];
    const at = rows.findIndex((r) => y < r.offsetTop + r.offsetHeight);
    shift(dragging, at < 0 ? rows.length - 1 : at);
  }
  function onup() {
    if (dragging !== null) saveOrder(dragging);
    dragging = null;
  }
  async function gripKey(e: KeyboardEvent, i: number, id: number) {
    const d = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0;
    if (!d) return;
    e.preventDefault();
    e.stopPropagation(); // not the selection
    if (!shift(id, i + d)) return;
    saveOrder(id);
    await tick();
    list.querySelectorAll<HTMLElement>('.grip')[i + d]?.focus();
  }

  async function move(d: number) {
    const i = snippets.findIndex((s) => s.id === selId);
    const next = snippets[Math.max(0, Math.min(snippets.length - 1, i + d))];
    if (next) selId = next.id;
    await tick();
    list.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }
  function onkeydown(e: KeyboardEvent) {
    if (ownKey(e.target, e.key)) return;
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') leaveButton(e.target);
    const s = results.ready() ? sel : null;
    if (e.key === 'ArrowDown' && s) move(1);
    else if (e.key === 'ArrowUp' && s) move(-1);
    else if (e.key === 'Enter') results.whenReady(() => sel?.readable && copy(sel));
    else if (e.key === 'Delete' && s && !draft && !(e.target instanceof HTMLInputElement && query)) del(s, e.repeat);
    else if (e.key === 'Escape') query = '';
    else return;
    e.preventDefault();
  }

  const focusOnMount = (el: HTMLInputElement) => el.focus();
</script>

<svelte:window {onkeydown} />

<section class="center">
  <div class="top">
    <input class="search" bind:value={query} placeholder="Search snippets…" spellcheck="false" aria-label="Search snippets" />
    <button class="btn" disabled={!!draft} onclick={add}><Icon name="plus" /> New</button>
  </div>
  <div class="tbody" bind:this={list} use:edges role="listbox" aria-label="Snippets">
    {#each snippets as s, i (s.id)}
      <div class="row" class:sel={s.id === selId} class:dragging={dragging === s.id} role="option" aria-selected={s.id === selId} tabindex="-1"
        onclick={() => (selId = s.id)} ondblclick={() => s.readable && copy(s)} onkeydown={() => {}}>
        {#if sorting}
          <button class="icon-btn small grip" title="Drag to move (or arrow keys)" aria-label="Move {s.name}" onkeydown={(e) => gripKey(e, i, s.id)}
            onpointerdown={(e) => ondown(e, s.id)} onpointermove={onmove} onpointerup={onup} onpointercancel={onup}><Icon name="grip" /></button>
        {:else}<span class="glyph"><Icon name="note" /></span>{/if}
        <span class="body">
          <span class="ellipsis">{s.name}</span>
          <span class="meta muted ellipsis">{s.preview.replace(/\s+/g, ' ').trim()}</span>
        </span>
      </div>
    {:else}
      <div class="empty muted">{query ? 'No matches' : 'Keep texts you often paste here. The first 8 also show in the recent copies menu.'}</div>
    {/each}
  </div>
</section>
<Splitter bind:size={asideW} id="clip.preview" def={280} min={200} max={640} after label="Resize preview" />

<aside>
  {#if draft}
    <form class="form" onsubmit={(e) => (e.preventDefault(), save())}>
      <h3 class="heading">{draft.id === null ? 'New snippet' : 'Edit snippet'}</h3>
      <input bind:value={draft.name} maxlength="60" placeholder="Name" aria-label="Name" readonly={draft.saving} use:focusOnMount />
      <textarea bind:value={draft.text} placeholder="Text" aria-label="Text" spellcheck="false" readonly={draft.saving}></textarea>
      <div class="actions">
        <button type="submit" class="btn small primary" disabled={draft.saving || !draft.name.trim() || !draft.text.trim()}><Icon name="save" /> Save</button>
        <button type="button" class="btn small" disabled={draft.saving} onclick={() => writing.open(null)}>Cancel</button>
      </div>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
    </form>
  {:else if sel}
    <div class="actions">
      {#if sel.readable}
        <button class="btn small" title="Copy (Enter)" onclick={() => copy(sel)}><Icon name="copy" /> Copy</button>
        <button class="btn small" onclick={() => edit(sel)}><Icon name="edit" /> Edit</button>
      {/if}
      <button class="btn small danger" class:armed={confirmDel === sel.id} title="Delete (Del)" onclick={() => del(sel)}
        onkeydown={(e) => e.repeat && e.preventDefault() /* Enter held down clicks again and again */}><Icon name="x" /> {confirmDel === sel.id ? 'Click again to delete' : 'Delete'}</button>
    </div>
    <h3 class="name">{sel.name}</h3>
    {#if error}<p class="error" role="alert">{error}</p>{:else if status}<p class="hint ok">{status}</p>{/if}
    <div class="preview surface"><pre>{text}</pre></div>
  {:else}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="empty muted">No snippet selected</div>
  {/if}
</aside>

<style>
  .center { display: flex; flex-direction: column; min-width: 0; min-height: 0; padding: 12px 8px; gap: 8px; }
  .top { display: flex; gap: 8px; }
  .search { flex: 1; }
  .tbody { position: relative; flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 4px; }
  .row {
    flex-shrink: 0; display: flex; align-items: center; gap: 6px; padding: 6px 12px 6px 6px; background: var(--card);
    border-radius: var(--r-md); cursor: default; transition: background var(--fast);
  }
  .row:hover { background: var(--card-hover); }
  .row.sel { background: var(--card-sel); }
  .row.dragging { opacity: 0.6; }
  .glyph { display: grid; place-items: center; flex: none; width: 24px; color: var(--muted); }
  .grip { cursor: grab; touch-action: none; }
  .dragging .grip { cursor: grabbing; }
  .body { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .meta { font-size: var(--fs-xs); min-height: 1.3em; }
  .empty { padding: 24px; text-align: center; }

  aside { min-width: 0; padding: 12px 8px; display: flex; flex-direction: column; gap: 8px; min-height: 0; }
  .form { flex: 1; min-height: 0; display: flex; flex-direction: column; gap: 8px; }
  .form textarea { flex: 1; min-height: 80px; resize: none; font: 12px/1.45 Consolas, 'Cascadia Mono', monospace; }
  .actions { display: flex; gap: 4px; flex-wrap: wrap; }
  .armed { color: var(--red); }
  .name { margin: 0; font-size: var(--fs-md); font-weight: 600; overflow-wrap: anywhere; }
  .preview { flex: 1; overflow: auto; padding: 8px; }
  .preview pre { margin: 0; white-space: pre-wrap; word-break: break-word; font: 12px/1.45 Consolas, 'Cascadia Mono', monospace; }
</style>
