<script lang="ts">
  import { leaveButton, ownKey } from '../../lib/commandbar';
  import { edges } from '../../lib/edges';
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick, untrack } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import Splitter from '../../lib/Splitter.svelte';
  import { relTime } from '../../lib/types';
  import { ticker } from '../timers/types';
  import { generations } from './generation';
  import type { Draft } from './snippets';
  import Snippets from './Snippets.svelte';
  import Thumb from './Thumb.svelte';
  import { kindLabel, title, type Clip, type Collection, type Snippet } from './types';

  let filter = $state('recent'); // recent | pinned | collection:<id> | snippets
  let query = $state('');
  let clips = $state<Clip[]>([]);
  let counts = $state({ recent: 0, pinned: 0, snippets: 0 });
  let collections = $state<Collection[]>([]);
  let selId = $state<number | null>(null);
  let asc = $state(false);
  let now = $state(Date.now());
  let editing = $state<number | 'new' | null>(null);
  let editName = $state('');
  let detail = $state<{ text: string; html: string | null; img: string | null }>({ text: '', html: null, img: null });
  let imageText = $state<string | null>(null); // the text found in the selected image (CB-10); null: not read
  let copyErr = $state<{ id: number; error: string } | null>(null);
  let draft = $state<Draft | null>(null); // the snippet being written: kept here, so looking at the history loses nothing
  let table = $state<HTMLDivElement>();
  let navW = $state(190);
  let asideW = $state(280);

  const sorted = $derived(asc ? [...clips].reverse() : clips);
  const sel = $derived(clips.find((c) => c.id === selId) ?? null);
  const collId = $derived(filter.startsWith('collection:') ? Number(filter.slice(11)) : null);

  const ask = () => Promise.all([
    filter === 'snippets' ? [] : invoke<Clip[]>('clip_list', { query, filter }),
    invoke<Clip[]>('clip_list', { query: '', filter: 'recent' }),
    invoke<Clip[]>('clip_list', { query: '', filter: 'pinned' }),
    invoke<Collection[]>('collection_list'),
    invoke<Snippet[]>('snippet_list', { query: '' }),
  ]);
  // The keys act on the current search's rows only (generation.ts). A new search or filter selects its first row.
  const results = generations<Awaited<ReturnType<typeof ask>>>(([list, all, pinned, colls, snippets], first) => {
    clips = list;
    counts = { recent: all.length, pinned: pinned.length, snippets: snippets.length };
    collections = colls;
    now = Date.now();
    if (first || !clips.some((c) => c.id === selId)) selId = sorted[0]?.id ?? null;
  });
  const reload = () => results.load(ask, false);

  $effect(() => {
    query;
    filter;
    untrack(() => results.load(ask, true));
  });

  type Detail = [text: string, html: string | null, imageText: string | null];
  // Preview: fetch full text / image for the selected clip.
  $effect(() => {
    const c = untrack(() => sel);
    selId;
    let url: string | null = null;
    let stale = false; // M5: set by the cleanup, so a reply landing after a switch never creates a URL
    detail = { text: '', html: null, img: null };
    imageText = copyErr = null;
    if (!c) return;
    (async () => {
      const [text, html, found] = await invoke<Detail>('clip_detail', { id: c.id });
      if (!stale) imageText = found;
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
    const uns = [
      listen('clips-changed', reload),
      listen('snippets-changed', reload),
      // The selected image was just read (its thumbnail comes with the same event).
      listen<number>('clip-image', async (e) => {
        if (e.payload !== selId) return;
        const found = (await invoke<Detail>('clip_detail', { id: e.payload }))[2];
        if (e.payload === selId) imageText = found;
      }),
    ];
    const stop = ticker(() => (now = Date.now()), 30_000); // relative times, only while shown
    return () => (uns.forEach((u) => u.then((f) => f())), stop());
  });

  async function copy(c: Clip, plain = false) {
    copyErr = null;
    await invoke('clip_copy', { id: c.id, plain }).catch((e) => (copyErr = { id: c.id, error: String(e) }));
  }
  function saveAsSnippet() {
    // Only a text shown in full: `detail` belongs to the selected clip once loaded.
    draft = { id: null, name: title({ text: detail.text }).slice(0, 60).trim(), text: detail.text };
    filter = 'snippets';
  }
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
    if (!results.ready()) return;
    const i = sorted.findIndex((c) => c.id === selId);
    const next = sorted[Math.max(0, Math.min(sorted.length - 1, i + d))];
    if (next) selId = next.id;
    await tick();
    table?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }

  function onkeydown(e: KeyboardEvent) {
    if (filter === 'snippets' || editing !== null || ownKey(e.target, e.key)) return;
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') leaveButton(e.target);
    const c = results.ready() ? sel : null;
    if (e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowUp') move(-1);
    else if (e.key === 'Enter') results.whenReady(() => sel && copy(sel));
    else if (e.key === 'Delete' && c) del(c);
    else if (e.key.toLowerCase() === 'p' && e.ctrlKey && c) pin(c);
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
    <button class:active={filter === 'snippets'} onclick={() => (filter = 'snippets')}>
      <Icon name="note" /> <span class="grow">Snippets</span> <span class="muted">{counts.snippets}</span>
    </button>
    <div class="section">
      <span class="grow heading">Collections</span>
      <button class="icon-btn small" title="New collection" aria-label="New collection" onclick={() => ((editing = 'new'), (editName = ''))}><Icon name="plus" /></button>
    </div>
    {#each collections as col (col.id)}
      {#if editing === col.id}
        <input class="name small" bind:value={editName} use:focusOnMount onblur={saveCollection}
          onkeydown={(e) => (e.key === 'Enter' ? saveCollection() : e.key === 'Escape' ? (editing = null) : null)} />
      {:else}
        <div class="coll" class:active={filter === `collection:${col.id}`}>
          <button class="grow ellipsis" onclick={() => (filter = `collection:${col.id}`)}
            ondblclick={() => ((editing = col.id), (editName = col.name))}>
            <Icon name="folder" /> {col.name} <span class="muted">{col.count}</span>
          </button>
          <button class="icon-btn small tool" title="Rename" aria-label="Rename {col.name}" onclick={() => ((editing = col.id), (editName = col.name))}><Icon name="edit" /></button>
          <button class="icon-btn small tool danger" title="Delete collection" aria-label="Delete {col.name}" onclick={() => deleteCollection(col.id)}><Icon name="x" /></button>
        </div>
      {/if}
    {/each}
    {#if editing === 'new'}
      <input class="name small" placeholder="Collection name" bind:value={editName} use:focusOnMount onblur={saveCollection}
        onkeydown={(e) => (e.key === 'Enter' ? saveCollection() : e.key === 'Escape' ? (editing = null) : null)} />
    {/if}
  </nav>
  <Splitter bind:size={navW} id="clip.nav" def={190} min={140} max={360} label="Resize collections" />

  {#if filter === 'snippets'}
    <Snippets bind:asideW bind:draft />
  {:else}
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
          <span class="c-title"><Thumb clip={c} />
            <span class="titles"><span class="ellipsis">{title(c) || '(empty)'}</span>
              {#if c.found}<span class="found muted ellipsis" title={c.found}>Text in image: {c.found}</span>{/if}</span>{#if c.pinned}<span class="pin"><Icon name="pin" /></span>{/if}</span>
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
        <button class="btn small" title="Copy (Enter)" onclick={() => copy(sel)}><Icon name="copy" /> Copy</button>
        {#if sel.kind !== 'text'}
          <button class="btn small" title={sel.kind === 'files' ? 'The paths, one per line' : sel.kind === 'image' ? 'The text found in the image' : 'Without its formatting'}
            onclick={() => copy(sel, true)}><Icon name="text" /> Copy as plain text</button>
        {/if}
        <button class="btn small" title="Pin (Ctrl+P)" onclick={() => pin(sel)}><Icon name="pin" /> {sel.pinned ? 'Unpin' : 'Pin'}</button>
        <button title="Delete (Del)" class="btn small danger" onclick={() => del(sel)}><Icon name="x" /> Delete</button>
      </div>
      <div class="actions">
        <select class="small" aria-label="Add to collection" value=""
          onchange={(e) => { const v = Number(e.currentTarget.value); if (v) addTo(sel, v); e.currentTarget.value = ''; }}>
          <option value="">Add to…</option>
          {#each collections.filter((col) => !sel.collections.includes(col.id)) as col (col.id)}
            <option value={col.id}>{col.name}</option>
          {/each}
        </select>
        {#if collId !== null}
          <button class="btn small" onclick={() => removeFrom(sel, collId)}>Remove from collection</button>
        {/if}
        {#if sel.kind === 'text' || sel.kind === 'html'}
          <button class="btn small" disabled={!detail.text || !!draft} title={draft ? 'Finish the snippet you are writing first' : undefined} onclick={saveAsSnippet}><Icon name="save" /> Save as snippet</button>
        {/if}
      </div>
      {#if copyErr?.id === sel.id}<p class="error" role="alert">{copyErr.error}</p>{/if}
      <div class="meta muted">{kindLabel[sel.kind]} · {new Date(sel.created_at).toLocaleString()}</div>
      <div class="preview surface">
        {#if sel.kind === 'image'}
          {#if detail.img}<img src={detail.img} alt={sel.text} />{/if}
          {#if imageText}
            <h4 class="heading">Text in image</h4>
            <pre>{imageText}</pre>
          {/if}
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
  {/if}
</div>

<style>
  .page { display: grid; height: 100%; min-height: 0; }
  nav { min-width: 0; padding: 12px 8px; display: flex; flex-direction: column; gap: 2px; overflow-y: auto; }
  nav button { display: flex; align-items: center; gap: 8px; text-align: left; padding: 6px 8px; }
  nav .active, nav button.active { background: var(--card-sel); }
  .grow { flex: 1; min-width: 0; }
  .section { display: flex; align-items: center; padding: 12px 0 4px 8px; }
  .coll { display: flex; align-items: center; border-radius: var(--r-sm); }
  .coll .tool { opacity: 0; }
  .coll:hover .tool, .coll .tool:focus-visible { opacity: 1; }
  .name { margin: 2px 0; }

  .center { display: flex; flex-direction: column; min-width: 0; min-height: 0; padding: 12px 8px; gap: 8px; container-type: inline-size; }
  .thead, .row { display: grid; grid-template-columns: minmax(0, 1fr) 70px 100px; align-items: center; gap: 8px; }
  /* A narrow list (small window, wide side panels) keeps title and date; the icon already shows the type. */
  @container (max-width: 320px) {
    .thead, .row { grid-template-columns: minmax(0, 1fr) auto; }
    .c-type { display: none; }
  }
  .thead { padding: 0 12px; font-size: var(--fs-xs); color: var(--muted); }
  .thead button { text-align: left; padding: 2px 0; color: var(--muted); }
  .tbody { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 4px; }
  .row {
    flex-shrink: 0; padding: 8px 12px; background: var(--card);
    border-radius: var(--r-md); cursor: default; transition: background var(--fast);
  }
  .row:hover { background: var(--card-hover); }
  .row.sel { background: var(--card-sel); }
  .c-title { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .c-title :global(svg) { flex-shrink: 0; }
  .titles { min-width: 0; display: flex; flex-direction: column; }
  .found { font-size: var(--fs-xs); }
  .pin { color: var(--amber); display: inline-flex; }

  aside { min-width: 0; padding: 12px 8px; display: flex; flex-direction: column; gap: 8px; min-height: 0; }
  .actions { display: flex; gap: 4px; flex-wrap: wrap; }
  .actions select { flex: 1; }
  .meta { font-size: var(--fs-xs); }
  .preview { flex: 1; overflow: auto; padding: 8px; }
  .preview pre { margin: 0; white-space: pre-wrap; word-break: break-word; font: 12px/1.45 Consolas, "Cascadia Mono", monospace; }
  .preview img { max-width: 100%; display: block; border-radius: var(--r-xs); }
  .preview h4 { margin: 12px 0 4px; }
  .preview ul { margin: 0; padding-left: 16px; }
  details { margin-top: 12px; }
  .empty { padding: 24px; text-align: center; }
</style>
