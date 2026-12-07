<script lang="ts">
  // Scratchpad page: saved notes on the left (resizable), the live scratchpad or the open note on the right.
  import { edges } from '../../lib/edges';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import Splitter from '../../lib/Splitter.svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import Card from './Card.svelte';

  interface Note {
    id: number;
    title: string;
    created_at: number;
    updated_at: number;
  }

  let notes = $state<Note[]>([]);
  let open = $state<number | null>(null); // null = the live scratchpad
  let text = $state(''); // what the editor shows (bound to the Card)
  let listW = $state(220);
  let renaming = $state<number | null>(null);
  let renameText = $state('');
  let confirmDel = $state<number | null>(null);
  let status = $state('');
  let error = $state('');
  let now = $state(Date.now());
  let card = $state<ReturnType<typeof Card>>();
  let picker = $state<HTMLInputElement>();
  let menu = $state(false);
  const current = $derived(notes.find((n) => n.id === open));

  const load = async () => {
    notes = await invoke<Note[]>('note_list');
    now = Date.now();
    if (open !== null && !notes.some((n) => n.id === open)) open = null;
  };

  onMount(() => {
    load();
    const un = listen('notes-changed', load);
    const stop = ticker(() => (now = Date.now()), 30_000); // relative times, only while shown
    return () => (un.then((f) => f()), stop());
  });

  const flash = (msg: string) => {
    status = msg;
    error = '';
    setTimeout(() => status === msg && (status = ''), 1500);
  };
  const fail = (err: unknown) => ((error = String(err)), (status = ''));

  async function saveAsNote() {
    try {
      await invoke('note_create', { text });
      flash('Saved as note');
    } catch (err) {
      fail(err);
    }
  }

  async function copy(n: Note) {
    try {
      // The open note: what's on screen, even if the autosave hasn't run yet.
      await navigator.clipboard.writeText(n.id === open ? text : await invoke<string>('note_get', { id: n.id }));
      flash('Copied');
    } catch (err) {
      fail(err);
    }
  }

  async function rename() {
    const id = renaming;
    renaming = null;
    if (id === null || !renameText.trim()) return;
    await invoke('note_rename', { id, title: renameText }).catch(fail);
  }

  async function del(n: Note) {
    if (confirmDel !== n.id) {
      confirmDel = n.id; // second click deletes
      setTimeout(() => confirmDel === n.id && (confirmDel = null), 3000);
      return;
    }
    confirmDel = null;
    if (open === n.id) open = null;
    await invoke('note_delete', { id: n.id }).catch(fail);
  }

  // Exports (SP-4) work on what is on screen, saved or not.
  type Kind = 'rich' | 'md' | 'html' | 'pdf';
  async function exportAs(kind: Kind) {
    menu = false;
    // Title and text together, before any await: switching notes meanwhile must not mix them.
    const [title, md] = [open === null ? 'Scratchpad' : (current?.title ?? 'Note'), text];
    try {
      const ex = await import('./export');
      if (kind === 'rich') return (await ex.copyRich(md), flash('Copied as rich text'));
      if (kind === 'pdf') return ex.print(title, md);
      const path = await (kind === 'md' ? ex.saveMarkdown : ex.saveHtml)(title, md);
      if (path) flash(`Saved ${path}`);
    } catch (err) {
      fail(err);
    }
  }

  function picked(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    card?.insertImages([...(input.files ?? [])]);
    input.value = '';
  }

  function focusOnMount(el: HTMLInputElement) {
    el.focus();
    el.select();
  }
</script>

<div class="page" style:grid-template-columns="{listW}px auto minmax(0, 1fr)">
  <nav aria-label="Notes" use:edges>
    <button class="item" class:sel={open === null} onclick={() => (open = null)}>
      <Icon name="notebook" /><span class="grow">Scratchpad</span>
    </button>
    <div class="section">SAVED NOTES</div>
    {#each notes as n (n.id)}
      {#if renaming === n.id}
        <input class="rename" bind:value={renameText} use:focusOnMount onblur={rename} maxlength="80" aria-label="Note title"
          onkeydown={(e) => (e.key === 'Enter' ? rename() : e.key === 'Escape' ? (renaming = null) : null)} />
      {:else}
        <div class="item note" class:sel={open === n.id}>
          <button class="open" onclick={() => (open = n.id)} ondblclick={() => ((renaming = n.id), (renameText = n.title))}
            title="{n.title} · edited {new Date(n.updated_at).toLocaleString()}">
            <Icon name="note" />
            <span class="grow ellipsis">{n.title}</span>
            <span class="time muted">{relTime(n.updated_at, now)}</span>
          </button>
          <span class="tools">
            <button title="Rename" aria-label="Rename {n.title}" onclick={() => ((renaming = n.id), (renameText = n.title))}><Icon name="edit" size={12} /></button>
            <button title="Copy text" aria-label="Copy {n.title}" onclick={() => copy(n)}><Icon name="copy" size={12} /></button>
            <button class="del" class:armed={confirmDel === n.id} title={confirmDel === n.id ? 'Click again to delete' : 'Delete'}
              aria-label="Delete {n.title}" onclick={() => del(n)}><Icon name="x" size={12} /></button>
          </span>
        </div>
      {/if}
    {:else}
      <div class="empty muted">"Save as note" keeps a copy of the scratchpad here.</div>
    {/each}
  </nav>
  <Splitter bind:size={listW} id="scratch.notes" def={220} min={150} max={420} label="Resize notes list" />
  <section class="editor">
    <header>
      <h3 class="grow ellipsis">{open === null ? 'Scratchpad' : (current?.title ?? 'Note')}</h3>
      <button class="action" onclick={() => picker?.click()} title="Insert an image (or paste / drop one)"><Icon name="image" /> Image</button>
      <input bind:this={picker} type="file" accept="image/png,image/jpeg,image/gif,image/webp" multiple hidden onchange={picked} />
      <div class="menu-wrap" onfocusout={(e) => !e.currentTarget.contains(e.relatedTarget as Node) && (menu = false)}>
        <button class="action" onclick={() => (menu = !menu)} aria-expanded={menu} aria-haspopup="menu" disabled={!text.trim()}>
          <Icon name="download" /> Export
        </button>
        {#if menu}
          <div class="menu" role="menu">
            <button role="menuitem" onclick={() => exportAs('rich')}><Icon name="copy" /> Copy as rich text</button>
            <button role="menuitem" onclick={() => exportAs('md')}><Icon name="note" /> Markdown file…</button>
            <button role="menuitem" onclick={() => exportAs('html')}><Icon name="html" /> HTML file…</button>
            <button role="menuitem" onclick={() => exportAs('pdf')}><Icon name="files" /> PDF (print)…</button>
          </div>
        {/if}
      </div>
      {#if open === null}
        <button class="action" onclick={saveAsNote} disabled={!text.trim()}><Icon name="save" /> Save as note</button>
      {:else}
        {#if current}<button class="action" onclick={() => copy(current)}><Icon name="copy" /> Copy</button>{/if}
        <button class="action" onclick={() => (open = null)}><Icon name="notebook" /> Back to scratchpad</button>
      {/if}
    </header>
    {#if status}<div class="status">{status}</div>{/if}
    {#if error}<div class="error">{error}</div>{/if}
    <div class="body">
      {#key open}<Card bind:this={card} page noteId={open} bind:text />{/key}
    </div>
  </section>
</div>

<style>
  .page { display: grid; height: 100%; min-height: 0; }
  nav { min-width: 0; padding: 10px 8px; display: flex; flex-direction: column; gap: 2px; overflow-y: auto; }
  .item { display: flex; align-items: center; gap: 8px; text-align: left; padding: 6px 8px; border-radius: 6px; min-width: 0; }
  .item.sel { background: var(--card-sel); }
  .note { padding: 0; }
  .note .open { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; text-align: left; padding: 6px 8px; }
  .note .open:hover { background: none; }
  .note:hover { background: var(--card-hover); }
  .note.sel:hover { background: var(--card-sel); }
  .time { font-size: 11px; white-space: nowrap; }
  .tools { display: none; flex: none; }
  .note:hover .tools, .note:focus-within .tools { display: flex; }
  .note:hover .time, .note:focus-within .time { display: none; }
  .tools button { padding: 4px; color: var(--muted); display: flex; }
  .tools button:hover { color: var(--text); }
  .tools .del:hover, .tools .del.armed { color: var(--red); }
  .grow { flex: 1; min-width: 0; }
  .section { padding: 14px 8px 4px; font-size: 10px; letter-spacing: 0.12em; color: var(--muted); }
  .rename { margin: 2px 0; padding: 4px 8px; }
  .empty { padding: 6px 8px; font-size: 12px; line-height: 1.4; }

  .editor { min-width: 0; min-height: 0; display: flex; flex-direction: column; }
  header { display: flex; align-items: center; gap: 6px; padding: 12px 20px 0; }
  h3 { margin: 0; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); font-weight: 400; }
  .action { display: flex; align-items: center; gap: 5px; background: var(--card); border: 1px solid var(--border); padding: 4px 10px; font-size: 12px; }
  .action:disabled { opacity: 0.4; cursor: default; }
  .menu-wrap { position: relative; }
  .menu { position: absolute; right: 0; top: calc(100% + 4px); z-index: 5; display: flex; flex-direction: column; min-width: 190px; padding: 4px;
    background: var(--panel); border: 1px solid var(--border); border-radius: 8px; box-shadow: 0 8px 24px rgb(0 0 0 / 0.35); }
  .menu button { display: flex; align-items: center; gap: 8px; padding: 6px 10px; text-align: left; font-size: 12px; border-radius: 5px; }
  .menu button:hover, .menu button:focus-visible { background: var(--card-hover); }
  .status { padding: 4px 20px 0; color: var(--green); font-size: 12px; }
  .error { padding: 4px 20px 0; color: var(--red); font-size: 12px; }
  .body { flex: 1; min-height: 0; }
  .body :global(.card.page) { padding-top: 10px; }
</style>
