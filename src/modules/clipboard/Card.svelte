<script lang="ts">
  import { edges } from '../../lib/edges';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import type { Conversion } from '../convert/convert';
  import { kindLabel, title, type Clip } from './types';

  // conv: the search text read as a conversion (flyout); shown as row 0 above the clips. onconvcopy: it was copied.
  let { query, conv = null, onconvcopy }: { query: string; conv?: Conversion | null; onconvcopy?: (c: Conversion) => void } = $props();
  let clips = $state<Clip[]>([]);
  let sel = $state(0);
  let now = $state(Date.now());
  let list: HTMLDivElement;
  let copied = $state(false);
  let session = 0; // this flyout opening (flyout-shown): clip_paste only pastes into its target
  const off = $derived(conv ? 1 : 0); // sel 0 is the conversion row when there is one

  async function load() {
    const all = await invoke<Clip[]>('clip_list', { query, filter: 'recent' });
    clips = all.slice(0, 100);
    sel = Math.min(sel, Math.max(0, clips.length - 1 + off));
    now = Date.now();
  }

  $effect(() => {
    query;
    sel = 0;
    load();
  });

  onMount(() => {
    const uns = [
      listen('clips-changed', load),
      listen<number>('flyout-shown', (e) => {
        session = e.payload;
        sel = 0;
        load();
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

  async function move(d: number) {
    sel = Math.max(0, Math.min(clips.length - 1 + off, sel + d));
    await tick();
    list?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }

  // A paste before the session lookup above returned asks for it itself instead of sending 0 (rejected silently).
  const paste = async (c: Clip) => invoke('clip_paste', { id: c.id, session: session || (session = await invoke<number>('paste_session')) });
  const del = (c: Clip) => invoke('clip_delete', { id: c.id });
  const pin = (c: Clip) => invoke('clip_pin', { id: c.id, pinned: !c.pinned });

  async function copyConv() {
    if (!conv) return;
    const c = conv;
    await navigator.clipboard.writeText(c.copy); // a normal copy: it lands in the history like any other
    onconvcopy?.(c);
    copied = true;
    setTimeout(() => (copied = false), 1200);
  }

  function onkeydown(e: KeyboardEvent) {
    const c = clips[sel - off];
    if (e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowUp') move(-1);
    else if (e.key === 'Enter' && conv && sel === 0) copyConv();
    else if (e.key === 'Enter' && c) paste(c);
    else if (e.key === 'Delete' && c) del(c);
    else if (e.key.toLowerCase() === 'p' && e.ctrlKey && c) pin(c);
    else return;
    e.preventDefault();
  }
</script>

<svelte:window {onkeydown} />

<div class="list" bind:this={list} use:edges role="listbox" aria-label="Clipboard history">
  {#if conv}
    <div class="item conv" class:sel={sel === 0} role="option" tabindex="-1" aria-selected={sel === 0} onclick={copyConv} onkeydown={() => {}}>
      <span class="glyph"><Icon name="convert" size={20} /></span>
      <span class="body">
        <span class="text ellipsis">= {conv.display}</span>
        <span class="meta muted">{copied ? 'Copied' : 'Conversion · Enter to copy'}</span>
      </span>
    </div>
  {/if}
  {#each clips as c, i (c.id)}
    <div
      class="item"
      class:sel={i + off === sel}
      role="option"
      tabindex="-1"
      aria-selected={i + off === sel}
      onclick={() => (sel = i + off)}
      ondblclick={() => paste(c)}
      onkeydown={() => {}}
    >
      <span class="glyph"><Icon name={c.kind} size={20} /></span>
      <span class="body">
        <span class="text ellipsis">{title(c) || '(empty)'}</span>
        <span class="meta muted">{kindLabel[c.kind]} · {relTime(c.created_at, now)}</span>
      </span>
      {#if c.pinned}<span class="pin" title="Pinned"><Icon name="pin" /></span>{/if}
      <button class="del" title="Delete" aria-label="Delete" onclick={(e) => (e.stopPropagation(), del(c))}><Icon name="x" /></button>
    </div>
  {:else}
    {#if !conv}<div class="empty muted">{query ? 'No matches' : 'Copy something to start'}</div>{/if}
  {/each}
</div>

<style>
  .list { flex: 1; min-height: 0; overflow-y: auto; padding: 0 8px 8px; display: flex; flex-direction: column; gap: 4px; }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 8px 7px 10px;
    background: var(--card);
    box-shadow: inset 0 0 0 1px var(--edge);
    border-radius: 8px;
    cursor: default;
    transition: background var(--fast);
    flex-shrink: 0;
  }
  /* Selection is the background only; the green glyph marks the conversion result (state), never the selected row. */
  .conv .glyph { color: var(--green); }
  .conv .text { font-weight: 600; }
  .item:hover { background: var(--card-hover); }
  .item.sel { background: var(--card-sel); }
  .glyph { color: var(--muted); display: flex; }
  .body { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .text { line-height: 1.35; }
  .meta { font-size: 11px; }
  .pin { color: var(--amber); display: flex; }
  .del { color: var(--muted); opacity: 0; padding: 3px; display: flex; }
  .item:hover .del, .item.sel .del { opacity: 1; }
  .del:hover { color: var(--red); }
  .empty { padding: 24px; text-align: center; }
</style>
