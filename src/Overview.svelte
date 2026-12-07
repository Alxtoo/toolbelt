<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { tick } from 'svelte';
  import { flip } from 'svelte/animate';
  import { prefersReducedMotion } from 'svelte/motion';
  import Icon from './lib/Icon.svelte';
  import { DEFAULT_LAYOUT, PIECES, available, dropIndex, moveBefore, patch, type OverviewItem } from './lib/layout';
  import { enabled, type Settings } from './lib/types';
  import AwakeToggle from './modules/awake/Toggle.svelte';
  import ClipboardRecent from './modules/clipboard/Recent.svelte';
  import MailCard from './modules/mail/Card.svelte';
  import MediaCard from './modules/media/Card.svelte';
  import ScratchCard from './modules/scratch/Card.svelte';
  import TimersCard from './modules/timers/Card.svelte';

  let { settings }: { settings: Settings | null } = $props();
  const on = (id: string) => enabled(settings, id);

  // The layout (config `overview`): cards in order, full or half width, shown or hidden. A disabled module's card
  // never shows. Edit mode works on a draft; Done saves it like any other setting.
  let draft = $state<OverviewItem[] | null>(null);
  let committed = $state<OverviewItem[] | null>(null); // just saved, until the settings-changed event brings it back
  $effect(() => {
    settings;
    committed = null;
  });
  const layout = $derived(draft ?? committed ?? settings?.overview ?? DEFAULT_LAYOUT);
  const usable = $derived(layout.filter((it) => available(it, on)));
  const cards = $derived(usable.filter((it) => it.shown));
  const hidden = $derived(usable.filter((it) => !it.shown));
  let error = $state('');
  let saving = $state(false);

  let grid = $state<HTMLElement>();
  const slots: Record<string, HTMLElement> = {};
  let dragging = $state<string | null>(null);

  const edit = () => ((draft = $state.snapshot(layout) as OverviewItem[]), (error = ''));
  const set = (id: string, p: Partial<OverviewItem>) => draft && (draft = patch(draft, id, p));

  async function done() {
    if (!draft) return;
    saving = true;
    try {
      const s = await invoke<Settings>('get_settings');
      const overview = $state.snapshot(draft) as OverviewItem[];
      await invoke('save_settings', { settings: { ...s, overview } });
      committed = overview;
      draft = null;
      error = '';
    } catch (err) {
      error = typeof err === 'object' && err ? Object.values(err as Record<string, string>).join(' ') : String(err);
    } finally {
      saving = false;
    }
  }

  // Drag to reorder (pointer events): the cards reflow live under the pointer. Positions come from layout boxes
  // (offset*), not getBoundingClientRect, so the reflow animation can't make the target flicker.
  function ondown(e: PointerEvent, id: string) {
    if (!draft || e.button !== 0 || (e.target as HTMLElement).closest('button:not(.grip)')) return;
    e.preventDefault();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragging = id;
  }
  function onmove(e: PointerEvent) {
    if (!dragging || !draft || !grid) return;
    const g = grid.getBoundingClientRect();
    const others = cards.filter((c) => c.id !== dragging);
    const boxes = others.map(({ id }) => ({ left: slots[id].offsetLeft, top: slots[id].offsetTop, width: slots[id].offsetWidth, height: slots[id].offsetHeight }));
    const i = dropIndex(e.clientX - g.left + grid.scrollLeft, e.clientY - g.top + grid.scrollTop, boxes);
    reorder(dragging, others[i]?.id ?? null);
  }
  function reorder(id: string, before: string | null) {
    if (!draft) return;
    const next = moveBefore(draft, id, before);
    if (next.some((it, k) => it.id !== draft![k].id)) draft = next;
  }
  // Keyboard: arrows on the grip move the card among the visible ones.
  async function onkey(e: KeyboardEvent, id: string) {
    const i = cards.findIndex((c) => c.id === id);
    const d = e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : 0;
    if (!d || i + d < 0 || i + d >= cards.length) return;
    e.preventDefault();
    reorder(id, d < 0 ? cards[i - 1].id : (cards[i + 2]?.id ?? null));
    await tick();
    slots[id]?.querySelector<HTMLElement>('.grip')?.focus();
  }
</script>

{#snippet piece(id: string)}
  {#if id === 'tools'}
    <div class="tools">
      {#if on('awake')}<AwakeToggle label />{/if}
      {#if on('ocr')}<button onclick={() => invoke('ocr_start')}><Icon name="scan-text" /> Copy text from screen</button>{/if}
      {#if on('colors')}<button onclick={() => invoke('color_start')}><Icon name="pipette" /> Pick a color</button>{/if}
    </div>
  {:else if id === 'media'}<MediaCard big />
  {:else if id === 'mail'}<MailCard big />
  {:else if id === 'timers'}<TimersCard big />
  {:else if id === 'scratch'}<ScratchCard />
  {:else if id === 'clipboard'}<ClipboardRecent />
  {/if}
{/snippet}

<!-- Two-column grid; each card takes one cell (half) or a whole row (full), in the saved order. -->
<div class="grid" class:editing={!!draft} bind:this={grid}>
  <div class="bar">
    {#if draft}
      <span class="muted hint">Drag cards to reorder.</span>
      {#each hidden as it (it.id)}
        <button class="chip" title="Show {PIECES[it.id].name}" onclick={() => set(it.id, { shown: true })}><Icon name="plus" size={12} /> {PIECES[it.id].name}</button>
      {/each}
      <span class="spacer"></span>
      {#if error}<span class="err">{error}</span>{/if}
      <button class="act" onclick={() => (draft = null)}>Cancel</button>
      <button class="act primary" disabled={saving} onclick={done}><Icon name="check" /> Done</button>
    {:else}
      <span class="spacer"></span>
      <button class="act quiet" onclick={edit}><Icon name="customize" /> Edit layout</button>
    {/if}
  </div>
  {#each cards as it (it.id)}
    <div class="slot" class:full={it.width === 'full'} class:dragging={dragging === it.id} bind:this={slots[it.id]}
      role="group" aria-label={PIECES[it.id].name} animate:flip={{ duration: prefersReducedMotion.current || dragging === it.id ? 0 : 160 }}
      onpointerdown={(e) => ondown(e, it.id)} onpointermove={onmove} onpointerup={() => (dragging = null)} onpointercancel={() => (dragging = null)}>
      <div class="content" inert={!!draft}>{@render piece(it.id)}</div>
      {#if draft}
        <div class="edit">
          <button class="grip" title="Drag to move (or arrow keys)" aria-label="Move {PIECES[it.id].name}" onkeydown={(e) => onkey(e, it.id)}><Icon name="grip" /></button>
          <button title={it.width === 'full' ? 'Half width' : 'Full width'} aria-label="{PIECES[it.id].name}: {it.width === 'full' ? 'half' : 'full'} width"
            onclick={() => set(it.id, { width: it.width === 'full' ? 'half' : 'full' })}><Icon name={it.width === 'full' ? 'half' : 'full'} /></button>
          <button title="Hide" aria-label="Hide {PIECES[it.id].name}" onclick={() => set(it.id, { shown: false })}><Icon name="hide" /></button>
        </div>
      {/if}
    </div>
  {:else}
    {#if !draft}<div class="muted empty">Nothing on the Overview. Use Edit layout to add cards.</div>{/if}
  {/each}
</div>

<style>
  .grid {
    position: relative; /* the slots' offset parent (drag positions) */
    height: 100%;
    overflow-y: auto;
    padding: 6px 14px 14px;
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
    align-content: start;
    gap: 10px;
  }
  .bar { grid-column: 1 / -1; display: flex; align-items: center; flex-wrap: wrap; gap: 6px; min-height: 26px; }
  .spacer { flex: 1; }
  .hint { font-size: 12px; margin-right: 4px; }
  .act { display: flex; align-items: center; gap: 5px; padding: 3px 9px; font-size: 12px; color: var(--muted); }
  .act:hover { color: var(--text); }
  .act.primary { background: var(--card-sel); color: var(--text); border: 1px solid var(--border); }
  .chip { display: flex; align-items: center; gap: 4px; padding: 2px 8px; font-size: 12px; background: var(--card); border: 1px dashed var(--border); color: var(--muted); }
  .chip:hover { color: var(--text); }
  .err { color: var(--red); font-size: 12px; }
  .empty { grid-column: 1 / -1; padding: 30px; text-align: center; }

  /* minmax(0, 1fr): an implicit `auto` track would grow to a long no-wrap title and push the card off-screen. */
  .slot { position: relative; min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr); border-radius: 9px; }
  .slot.full { grid-column: 1 / -1; }
  .content { min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr); }
  .editing .slot { cursor: grab; touch-action: none; outline: 1px dashed rgb(255 255 255 / 0.2); outline-offset: 2px; }
  .editing .content { opacity: 0.75; }
  .slot.dragging { cursor: grabbing; z-index: 1; outline-color: rgb(255 255 255 / 0.45); }
  .slot.dragging .content { opacity: 0.5; }
  .edit {
    position: absolute; top: 6px; right: 6px; display: flex; gap: 2px; padding: 2px;
    background: rgb(12 13 17 / 0.85); border: 1px solid var(--border); border-radius: 8px;
  }
  .edit button { display: grid; place-items: center; width: 24px; height: 22px; padding: 0; color: var(--muted); }
  .edit button:hover { color: var(--text); }
  .grip { cursor: grab; }

  .tools { display: flex; flex-wrap: wrap; gap: 8px; }
  .tools button { display: flex; align-items: center; gap: 6px; padding: 5px 10px; background: var(--card); color: var(--muted); }
  .tools button:hover { color: var(--text); }
</style>
