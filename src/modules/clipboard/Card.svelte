<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { relTime } from '../../lib/types';
  import type { Conversion } from '../convert/convert';
  import { kindLabel, title, type Clip } from './types';

  // conv: the search text read as a conversion (flyout); shown as row 0 above the clips.
  let { query, conv = null }: { query: string; conv?: Conversion | null } = $props();
  let clips = $state<Clip[]>([]);
  let sel = $state(0);
  let now = $state(Date.now());
  let list: HTMLDivElement;
  let newestId = $state<number | null>(null);
  let copied = $state(false);
  const off = $derived(conv ? 1 : 0); // sel 0 is the conversion row when there is one

  async function load() {
    const all = await invoke<Clip[]>('clip_list', { query, filter: 'recent' });
    clips = all.slice(0, 100);
    if (!query) newestId = all[0]?.id ?? null;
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
      listen('flyout-shown', () => {
        sel = 0;
        load();
      }),
    ];
    return () => uns.forEach((u) => u.then((f) => f()));
  });

  async function move(d: number) {
    sel = Math.max(0, Math.min(clips.length - 1 + off, sel + d));
    await tick();
    list?.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }

  const paste = (c: Clip) => invoke('clip_paste', { id: c.id });
  const del = (c: Clip) => invoke('clip_delete', { id: c.id });
  const pin = (c: Clip) => invoke('clip_pin', { id: c.id, pinned: !c.pinned });

  async function copyConv() {
    if (!conv) return;
    await navigator.clipboard.writeText(conv.copy); // a normal copy: it lands in the history like any other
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

<div class="list" bind:this={list} role="listbox" aria-label="Clipboard history">
  {#if conv}
    <div class="item conv" class:sel={sel === 0} role="option" tabindex="-1" aria-selected={sel === 0} onclick={copyConv} onkeydown={() => {}}>
      <span class="glyph"><Icon name="convert" /></span>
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
      class:new={c.id === newestId}
      role="option"
      tabindex="-1"
      aria-selected={i + off === sel}
      onclick={() => (sel = i + off)}
      ondblclick={() => paste(c)}
      onkeydown={() => {}}
    >
      <span class="glyph"><Icon name={c.kind} /></span>
      <span class="body">
        <span class="text ellipsis">{title(c) || '(empty)'}</span>
        <span class="meta muted">{kindLabel[c.kind]} · {relTime(c.created_at, now)}</span>
      </span>
      {#if c.pinned}<span class="pin" title="Pinned"><Icon name="pin" size={12} /></span>{/if}
      <button class="del" title="Delete" aria-label="Delete" onclick={(e) => (e.stopPropagation(), del(c))}><Icon name="x" size={12} /></button>
    </div>
  {:else}
    {#if !conv}<div class="empty muted">{query ? 'No matches' : 'Copy something to start'}</div>{/if}
  {/each}
</div>

<style>
  .list { flex: 1; min-height: 0; overflow-y: auto; padding: 0 8px 8px; display: flex; flex-direction: column; gap: 4px; }
  .item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 8px 7px 12px;
    background: var(--card);
    border-radius: 8px;
    cursor: default;
    transition: background var(--fast);
    flex-shrink: 0;
  }
  .item::before {
    content: '';
    position: absolute;
    left: 0; top: 6px; bottom: 6px;
    width: 3px;
    border-radius: 2px;
    background: var(--grey);
  }
  .item.new::before, .item.conv::before { background: var(--green); }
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
