<script lang="ts">
  // Scratchpad: one note, autosaved 500 ms after typing stops. `page` = the full-height main-window page.
  // noteId: edit that saved note instead (same autosave); `text` mirrors the content out so the page can snapshot it.
  // The page edits with the live Markdown editor (editor.ts, loaded on demand); the Overview card stays a plain
  // textarea over the same Markdown.
  import type { Editor } from './editor';
  import { draft } from './draft';
  import { needsRenderer } from './syntax';
  import { invoke } from '../../lib/ipc';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';

  let { page = false, noteId = null, text = $bindable('') }: { page?: boolean; noteId?: number | null; text?: string } = $props();
  // Fixed for this instance: the page re-creates the Card ({#key}) to switch notes, and the flush-on-destroy
  // must save to the note it was editing, not read the parent's new value.
  // svelte-ignore state_referenced_locally
  const id = noteId;
  let value = $state('');
  let ready = $state(false); // the text was read: only then can it be edited
  $effect(() => {
    text = value;
  });
  let error = $state('');
  let area = $state<HTMLTextAreaElement>();
  let host = $state<HTMLDivElement>();
  let ed: Editor | undefined;
  let gone = false;

  const pad = draft({
    id,
    read: () => (id === null ? invoke<string>('scratch_get') : invoke<string>('note_get', { id })),
    write: (text) => (id === null ? invoke('scratch_set', { text }) : invoke('note_update', { id, text })),
    show: (t, first) => {
      ready = true;
      value = t;
      if (!page) return;
      if (first) startEditor(t);
      else ed?.set(t);
    },
    error: (m) => (error = m),
    typing: () => (page ? !!ed?.view.hasFocus : document.activeElement === area),
  });
  const oninput = (e: Event) => pad.edit((e.currentTarget as HTMLTextAreaElement).value);

  async function startEditor(t: string) {
    try {
      // The renderer chunk (math, tables) in parallel with the editor, only when the text needs it (SP-3).
      const [{ createEditor, preload }] = await Promise.all([import('./editor'), needsRenderer(t) && import('./markdown')]);
      await preload(t);
      if (gone || !host) return;
      ed = createEditor(host, t, {
        label: id === null ? 'Scratchpad' : 'Note',
        change: (s) => ((value = s), pad.edit(s)),
        blur: pad.save,
        error: (m) => (error = m),
      });
    } catch (err) {
      error = `Editor failed to load: ${err}`;
    }
  }

  /** The page's "Image" button. */
  export function insertImages(files: File[]) {
    ed?.insertImages(files);
  }

  /** Before another note takes this one's place: false when the latest typed text couldn't be saved (the error shows here). */
  export const save = () => pad.save();

  onMount(() => {
    pad.load();
    // Edits from the other surface; never overwrite what is being typed here. The event carries no text (H1-01).
    const un = listen('scratch-changed', () => (id === null ? pad.load() : undefined));
    return () => ((gone = true), pad.close(), ed?.destroy(), un.then((f) => f()));
  });
</script>

<div class="card surface" class:page>
  {#if !page}<h3 class="heading">Scratchpad</h3>{/if}
  {#if page}
    <!-- svelte-ignore a11y_no_static_element_interactions (keys are for the editor inside) -->
    <div class="md" bind:this={host} onkeydown={(e) => e.key !== 'Escape' && e.stopPropagation()}></div>
  {:else}
    <textarea bind:this={area} bind:value readonly={!ready} {oninput} onblur={pad.save} onkeydown={(e) => e.key !== 'Escape' && e.stopPropagation()}
      placeholder="Notes, snippets, anything…" spellcheck="false" aria-label={id === null ? 'Scratchpad' : 'Note'}></textarea>
  {/if}
  {#if error}<div class="error">{error}</div>{/if}
  {#if error && !ready}<button class="btn small retry" onclick={pad.load}>Retry</button>{/if}
</div>

<style>
  .card { min-width: 0; padding: 12px; display: flex; flex-direction: column; gap: 4px; }
  .card.page { height: 100%; padding: 16px 20px; background: none; box-shadow: none; border-radius: 0; }
  h3 { margin: 0 0 4px; }
  textarea { font: 12.5px/1.45 'Cascadia Mono', Consolas, monospace; background: var(--bg); resize: none; min-height: 0; height: calc(6 * 1.45em + 14px); }
  .retry { align-self: flex-start; }
  .md { flex: 1; min-height: 0; }
</style>
