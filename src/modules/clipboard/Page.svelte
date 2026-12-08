<script lang="ts">
  import { edges } from '../../lib/edges';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import Splitter from '../../lib/Splitter.svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import { kindLabel, title, type Clip, type Collection } from './types';

  let filter = $state('recent'); // recent | pinned | collection:<id>
  let query = $state('');
  let clips = $state<Clip[]>([]);
  let counts = $state({ recent: 0, pinned: 0 });
  let collections = $state<Collection[]>([]);
  let selId = $state<number | null>(null);
  let asc = $state(false);
  let now = $state(Date.now());
  let editing = $state<number | 'new' | null>(null);
  let editName = $state('');
  let detail = $state<{ text: string; html: string | null; img: string | null }>({ text: '', html: null, img: null });
  let table: HTMLDivElement;
  let navW = $state(190);
  let asideW = $state(280);

  const sorted = $derived(asc ? [...clips].reverse() : clips);
  const sel = $derived(clips.find((c) => c.id === selId) ?? null);
  const collId = $derived(filter.startsWith('collection:') ? Number(filter.slice(11)) : null);

  async function load() {
    const [list, all, pinned, colls] = await Promise.all([
      invoke<Clip[]>('clip_list', { query, filter }),
      invoke<Clip[]>('clip_list', { query: '', filter: 'recent' }),
      invoke<Clip[]>('clip_list', { query: '', filter: 'pinned' }),
      invoke<Collection[]>('collection_list'),
    ]);
    clips = list;
    counts = { recent: all.length, pinned: pinned.length };
    collections = colls;
    now = Date.now();
    if (!clips.some((c) => c.id === selId)) selId = clips[0]?.id ?? null;
  }

  $effect(() => {
    query;
    filter;
    load();
  });

  // Preview: fetch full text / image for the selected clip.
  $effect(() => {
    const c = sel;
    let url: string | null = null;
    let stale = false; // M5: set by the cleanup, so a reply landing after a switch never creates a URL
    detail = { text: '', html: null, img: null };
    if (!c) return;
    (async () => {
      const [text, html] = await invoke<[string, string | null]>('clip_detail', { id: c.id });
      if (c.kind === 'image') {
        // ArrayBuffer over the IPC protocol; a number[] if IPC ever falls back to postMessage (the 0.2.0 bug): both work.
        const buf = await invoke<ArrayBuffer | number[]>('clip_image', { id: c.id }).catch(() => null);
        if (stale) return;
        if (buf) url = URL.createObjectURL(new Blob([new Uint8Array(buf)], { type: 'image/png' }));
      }
      if (!stale) detail = { text, html, img: url };
    })();
    return () => {
      stale = true;
      if (url) URL.revokeObjectURL(url);
    };
  });

  onMount(() => {
    const un = listen('clips-changed', load);
    const stop = ticker(() => (now = Date.now()), 30_000); // relative times, only while shown
    return () => (un.then((f) => f()), stop());
  });

  const copy = (c: Clip) => invoke('clip_copy', { id: c.id });
  const del = (c: Clip) => invoke('clip_delete', { id: c.id });
  const pin = (c: Clip) => invoke('clip_pin', { id: c.id, pinned: !c.pinned });
  const addTo = (c: Clip, collectionId: number) => invoke('collection_add', { collectionId, clipId: c.id });
  const removeFrom = (c: Clip, collectionId: number) => invoke('collection_remove', { collectionId, clipId: c.id });

  async function saveCollection() {
    const name = editName.trim();
    if (name && editing === 'new') await invoke('collection_create', { name });
    else if (name && typeof editing === 'number') await invoke('collection_rename', { id: editing, name });
    editing = null;
  }

  async function deleteCollection(id: number) {
    await invoke('collection_delete', { id });
    if (filter === `collection:${id}`) filter = 'recent';
  }

  async function move(d: number) {
    const i = sorted.findIndex((c) => c.id === selId);
    const next = sorted[Math.max(0, Math.min(sorted.length - 1, i + d))];
    if (next) selId = next.id;
    await tick();
    table?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }

  function onkeydown(e: KeyboardEvent) {
    if (editing !== null || (e.target as HTMLElement).tagName === 'SELECT') return;
    if (e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowUp') move(-1);
    else if (e.key === 'Enter' && sel) copy(sel);
    else if (e.key === 'Delete' && sel) del(sel);
    else if (e.key.toLowerCase() === 'p' && e.ctrlKey && sel) pin(sel);
    else if (e.key === 'Escape') query = '';
    else return;
    e.preventDefault();
  }

  function focusOnMount(el: HTMLInputElement) {
    el.focus();
    el.select();
  }
</script>

<svelte:window {onkeydown} />

<div class="page" style:grid-template-columns="minmax(0, {navW}px) auto minmax(220px, 1fr) auto minmax(0, {asideW}px)">
  <nav use:edges>
    <button class:active={filter === 'recent'} onclick={() => (filter = 'recent')}>
      <Icon name="clock" /> <span class="grow">Recent</span> <span class="muted">{counts.recent}</span>
    </button>
    <button class:active={filter === 'pinned'} onclick={() => (filter = 'pinned')}>
      <Icon name="pin" /> <span class="grow">Pinned</span> <span class="muted">{counts.pinned}</span>
    </button>
    <div class="section">
      <span class="grow">COLLECTIONS</span>
      <button title="New collection" aria-label="New collection" onclick={() => ((editing = 'new'), (editName = ''))}><Icon name="plus" size={12} /></button>
    </div>
    {#each collections as col (col.id)}
      {#if editing === col.id}
        <input class="name" bind:value={editName} use:focusOnMount onblur={saveCollection}
          onkeydown={(e) => (e.key === 'Enter' ? saveCollection() : e.key === 'Escape' ? (editing = null) : null)} />
      {:else}
        <div class="coll" class:active={filter === `collection:${col.id}`}>
          <button class="grow ellipsis" onclick={() => (filter = `collection:${col.id}`)}
            ondblclick={() => ((editing = col.id), (editName = col.name))}>
            <Icon name="folder" /> {col.name} <span class="muted">{col.count}</span>
          </button>
          <button class="tool" title="Rename" aria-label="Rename {col.name}" onclick={() => ((editing = col.id), (editName = col.name))}><Icon name="edit" size={12} /></button>
          <button class="tool" title="Delete collection" aria-label="Delete {col.name}" onclick={() => deleteCollection(col.id)}><Icon name="x" size={12} /></button>
        </div>
      {/if}
    {/each}
    {#if editing === 'new'}
      <input class="name" placeholder="Collection name" bind:value={editName} use:focusOnMount onblur={saveCollection}
        onkeydown={(e) => (e.key === 'Enter' ? saveCollection() : e.key === 'Escape' ? (editing = null) : null)} />
    {/if}
  </nav>
  <Splitter bind:size={navW} id="clip.nav" def={190} min={140} max={360} label="Resize collections" />

  <section class="center">
    <input class="search" bind:value={query} placeholder="Search clipboard…" spellcheck="false" aria-label="Search clipboard" />
    <div class="thead">
      <span class="c-title">Title</span>
      <span class="c-type">Type</span>
      <button class="c-date" onclick={() => (asc = !asc)} title="Sort by time">Date {asc ? '↑' : '↓'}</button>
    </div>
    <div class="tbody" bind:this={table} use:edges role="listbox" aria-label="Clips">
      {#each sorted as c (c.id)}
        <div class="row" class:sel={c.id === selId} role="option" aria-selected={c.id === selId} tabindex="-1"
          onclick={() => (selId = c.id)} ondblclick={() => copy(c)} onkeydown={() => {}}>
          <span class="c-title"><Icon name={c.kind} /> <span class="ellipsis">{title(c) || '(empty)'}</span>{#if c.pinned}<span class="pin"><Icon name="pin" size={11} /></span>{/if}</span>
          <span class="c-type muted">{kindLabel[c.kind]}</span>
          <span class="c-date muted" title={new Date(c.created_at).toLocaleString()}>{relTime(c.created_at, now)}</span>
        </div>
      {:else}
        <div class="empty muted">{query ? 'No matches' : 'Nothing here yet'}</div>
      {/each}
    </div>
  </section>
  <Splitter bind:size={asideW} id="clip.preview" def={280} min={200} max={640} after label="Resize preview" />

  <aside>
    {#if sel}
      <div class="actions">
        <button title="Copy (Enter)" onclick={() => copy(sel)}><Icon name="copy" /> Copy</button>
        <button title="Pin (Ctrl+P)" onclick={() => pin(sel)}><Icon name="pin" /> {sel.pinned ? 'Unpin' : 'Pin'}</button>
        <button title="Delete (Del)" class="danger" onclick={() => del(sel)}><Icon name="x" /> Delete</button>
      </div>
      <div class="actions">
        <select aria-label="Add to collection" value=""
          onchange={(e) => { const v = Number(e.currentTarget.value); if (v) addTo(sel, v); e.currentTarget.value = ''; }}>
          <option value="">Add to collection…</option>
          {#each collections.filter((col) => !sel.collections.includes(col.id)) as col (col.id)}
            <option value={col.id}>{col.name}</option>
          {/each}
        </select>
        {#if collId !== null}
          <button onclick={() => removeFrom(sel, collId)}>Remove from collection</button>
        {/if}
      </div>
      <div class="meta muted">{kindLabel[sel.kind]} · {new Date(sel.created_at).toLocaleString()}</div>
      <div class="preview">
        {#if sel.kind === 'image'}
          {#if detail.img}<img src={detail.img} alt={sel.text} />{/if}
        {:else if sel.kind === 'files'}
          <ul>{#each detail.text.split('\n') as f}<li class="ellipsis" title={f}>{f}</li>{/each}</ul>
        {:else}
          <pre>{detail.text}</pre>
          {#if detail.html}
            <details><summary class="muted">HTML source</summary><pre>{detail.html}</pre></details>
          {/if}
        {/if}
      </div>
    {:else}
      <div class="empty muted">Select an item</div>
    {/if}
  </aside>
</div>

<style>
  .page { display: grid; height: 100%; min-height: 0; }
  nav { min-width: 0; padding: 10px 8px; display: flex; flex-direction: column; gap: 2px; overflow-y: auto; }
  nav button { display: flex; align-items: center; gap: 8px; text-align: left; padding: 6px 8px; }
  nav .active, nav button.active { background: var(--card-sel); }
  .grow { flex: 1; min-width: 0; }
  .section { display: flex; align-items: center; padding: 14px 8px 4px; font-size: 10px; letter-spacing: 0.12em; color: var(--muted); }
  .section button { padding: 2px 4px; }
  .coll { display: flex; align-items: center; border-radius: 6px; }
  .coll .tool { opacity: 0; padding: 4px; color: var(--muted); }
  .coll:hover .tool { opacity: 1; }
  .name { margin: 2px 0; padding: 4px 8px; }

  .center { display: flex; flex-direction: column; min-width: 0; min-height: 0; padding: 10px; gap: 8px; container-type: inline-size; }
  .thead, .row { display: grid; grid-template-columns: minmax(0, 1fr) 70px 100px; align-items: center; gap: 8px; }
  /* A narrow list (small window, wide side panels) keeps title and date; the icon already shows the type. */
  @container (max-width: 320px) {
    .thead, .row { grid-template-columns: minmax(0, 1fr) auto; }
    .c-type { display: none; }
  }
  .thead { padding: 0 10px; font-size: 11px; color: var(--muted); }
  .thead button { text-align: left; padding: 2px 0; color: var(--muted); }
  .tbody { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 3px; }
  .row {
    flex-shrink: 0; padding: 7px 10px; background: var(--card);
    border-radius: 8px; cursor: default; transition: background var(--fast);
  }
  .row:hover { background: var(--card-hover); }
  .row.sel { background: var(--card-sel); }
  .c-title { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .c-title :global(svg) { flex-shrink: 0; }
  .pin { color: var(--amber); display: inline-flex; }

  aside { min-width: 0; padding: 10px; display: flex; flex-direction: column; gap: 8px; min-height: 0; }
  .actions { display: flex; gap: 4px; flex-wrap: wrap; }
  .actions button { display: flex; align-items: center; gap: 4px; background: var(--card); }
  .actions button:hover { background: var(--card-hover); }
  .actions select { flex: 1; min-width: 0; padding: 4px 6px; }
  .danger:hover { color: var(--red); }
  .meta { font-size: 11px; }
  .preview { flex: 1; overflow: auto; background: var(--card); border-radius: 8px; padding: 8px; }
  .preview pre { margin: 0; white-space: pre-wrap; word-break: break-word; font: 12px/1.45 Consolas, "Cascadia Mono", monospace; }
  .preview img { max-width: 100%; display: block; border-radius: 4px; }
  .preview ul { margin: 0; padding-left: 16px; }
  details { margin-top: 10px; }
  .empty { padding: 24px; text-align: center; }
</style>
