<script lang="ts">
  // The recent copies and the first snippets at the mouse (CB-8, CB-12): hovering a row copies it, with Shift held as
  // plain text (CB-11). Rust shows, places and closes the window (modules/clipboard/quick.rs) and sizes it from the row
  // height, divider, padding and border below.
  import { invoke } from './lib/ipc';
  import { onMount } from 'svelte';
  import Icon from './lib/Icon.svelte';
  import { relTime } from './lib/types';
  import { hoverCopy, pointer } from './modules/clipboard/hoverCopy';
  import Thumb from './modules/clipboard/Thumb.svelte';
  import { title, type Clip } from './modules/clipboard/types';

  type Rows = { clips: Clip[]; snippets: [id: number, name: string][]; still: boolean };
  // A row's key: "clip:<id>" or "snippet:<id>"; "plain:<id>" is the same clip copied as plain text.
  let rows = $state<Rows | null>(null); // null: closed, or not loaded yet
  let over = $state<string | null>(null);
  let plain = false; // Shift was held over this row
  let copied = $state<string | null>(null);
  let failed = $state<{ key: string; error: string } | null>(null);
  let now = $state(0);
  let open = false;
  let opening = 0;
  let moved = pointer(false);
  const rowOf = (key: string) => key.replace('plain:', 'clip:');

  const hover = hoverCopy<string>(
    (key) => {
      const [kind, id] = key.split(':');
      return kind === 'snippet' ? invoke('snippet_copy', { id: +id }) : invoke('quick_copy', { id: +id, plain: kind === 'plain' });
    },
    {
      done(key, error) {
        if (error === null) copied = key;
        failed = error === null ? null : { key: rowOf(key), error };
      },
      picked: () => invoke('quick_close'),
    },
  );

  // Emptied on closing, so an earlier opening's rows can neither flash nor be copied.
  async function sync() {
    const shown = !document.documentElement.hasAttribute('data-hidden');
    if (shown === open) return;
    open = shown;
    const n = ++opening;
    hover.reset();
    rows = over = copied = failed = null;
    if (!open) return;
    const list = await invoke<Rows>('quick_list');
    if (n !== opening) return;
    now = Date.now();
    moved = pointer(list.still);
    rows = list;
  }

  onMount(() => {
    sync();
    document.addEventListener('window-shown', sync);
    return () => document.removeEventListener('window-shown', sync);
  });

  // The menu opens with the pointer in its padding (quick_rect), so a pointer on a row has really moved there. Enter
  // counts too: the pointer may already rest on a row when the list arrives, and no move follows then. A small screen can
  // put a row under it (`still`): then the row is neither lit nor copied until the pointer moves.
  // Shift counts until the pointer leaves the row: letting it go to press Ctrl+V must not copy the formatting back.
  function keyFor(e: MouseEvent, row: string) {
    plain = e.shiftKey || (plain && over === row);
    over = row;
    return plain ? row.replace('clip:', 'plain:') : row;
  }
  const move = (e: PointerEvent, row: string) => {
    if (moved(e)) hover.enter(keyFor(e, row));
  };
  function leave() {
    over = null;
    hover.leave();
  }
  const label = (c: Clip) => (c.kind === 'image' ? `${title(c)} · ${relTime(c.created_at, now)}` : title(c) || '(empty)');
</script>

<svelte:window oncontextmenu={(e) => e.preventDefault()} />

{#snippet row(key: string, text: string, clip: Clip | null)}
  {@const error = failed?.key === key ? failed.error : null}
  <button class="row" class:on={over === key} class:err={error} tabindex="-1" onpointerenter={(e) => move(e, key)} onpointermove={(e) => move(e, key)}
    onpointerleave={leave} onmousedown={(e) => e.preventDefault()} onclick={(e) => hover.click(keyFor(e, key))}>
    {#if clip}<Thumb {clip} />{:else}<span class="glyph"><Icon name="note" /></span>{/if}
    <span class="text ellipsis">{error ?? text}</span>
    {#if copied && rowOf(copied) === key && !error}
      {#if copied !== key}<span class="muted plain">plain text</span>{/if}
      <span class="ok check"><Icon name="check" /></span>
    {/if}
  </button>
{/snippet}

<div class="menu">
  {#if rows}
    {#each rows.clips as c (c.id)}{@render row(`clip:${c.id}`, label(c), c)}{:else}<div class="row muted">Copy something to start</div>{/each}
    {#if rows.snippets.length}<div class="divider" role="separator"></div>{/if}
    {#each rows.snippets as [id, name] (id)}{@render row(`snippet:${id}`, name, null)}{/each}
  {/if}
</div>

<style>
  /* The window is exactly the menu: no room for a shadow. */
  .menu { height: 100%; overflow: hidden; box-shadow: none; }
  .row { display: flex; align-items: center; flex: none; gap: 8px; height: 28px; padding: 0 8px 0 6px; font-size: var(--fs-sm); background: none; }
  .row.on { background: var(--card-sel); }
  .divider { flex: none; height: 1px; margin: 4px 6px; background: var(--border); }
  .glyph { display: grid; place-items: center; flex: none; width: 28px; color: var(--muted); }
  .check { display: flex; flex: none; }
  .plain { flex: none; font-size: var(--fs-xs); }
  .text { flex: 1; min-width: 0; }
</style>
