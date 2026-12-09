<script lang="ts">
  // Scratchpad: one note, autosaved 500 ms after typing stops. `page` = the full-height main-window page.
  // noteId: edit that saved note instead (same autosave); `text` mirrors the content out so the page can snapshot it.
  // The page edits with the live Markdown editor (editor.ts, loaded on demand); the Overview card stays a plain
  // textarea over the same Markdown.
  import type { Editor } from './editor';
  import { needsRenderer } from './syntax';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';

  let { page = false, noteId = null, text = $bindable('') }: { page?: boolean; noteId?: number | null; text?: string } = $props();
  // Fixed for this instance: the page re-creates the Card ({#key}) to switch notes, and the flush-on-destroy
  // must save to the note it was editing, not read the parent's new value.
  // svelte-ignore state_referenced_locally
  const id = noteId;
  let value = $state('');
  // Last typed text, outside Svelte's state: a teardown (switching notes) sees state as it was before the batch
  // that caused it, so an edit landing in that same batch would be missed by the flush-on-destroy.
  let typed = '';
  $effect(() => {
    text = value;
  });
  let error = $state('');
  let area = $state<HTMLTextAreaElement>();
  let host = $state<HTMLDivElement>();
  let ed: Editor | undefined;
  let gone = false;
  let timer: number | undefined;

  async function save() {
    if (timer === undefined) return;
    clearTimeout(timer);
    timer = undefined;
    try {
      await (id === null ? invoke('scratch_set', { text: typed }) : invoke('note_update', { id, text: typed }));
      error = '';
    } catch (err) {
      error = String(err);
    }
  }

  function edited(t: string) {
    typed = t;
    clearTimeout(timer);
    timer = window.setTimeout(save, 500);
  }
  const oninput = (e: Event) => edited((e.currentTarget as HTMLTextAreaElement).value);

  async function startEditor(t: string) {
    try {
      // The renderer chunk (math, tables) in parallel with the editor, only when the text needs it (SP-3).
      const [{ createEditor, preload }] = await Promise.all([import('./editor'), needsRenderer(t) && import('./markdown')]);
      await preload(t);
      if (gone || !host) return;
      ed = createEditor(host, t, {
        label: id === null ? 'Scratchpad' : 'Note',
        change: (s) => ((value = s), edited(s)),
        blur: save,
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

  onMount(() => {
    const get = id === null ? invoke<string>('scratch_get') : invoke<string>('note_get', { id });
    get.then(
      (t) => {
        value = t;
        if (page) startEditor(t);
      },
      (err) => (error = String(err)),
    );
    // Edits from the other surface; never overwrite what is being typed here.
    const un = listen('scratch-changed', async () => {
      if (id !== null) return;
      const t = await invoke<string>('scratch_get'); // the event carries no text (H1-01)
      const typing = page ? ed?.view.hasFocus : document.activeElement === area;
      if (!gone && !typing && timer === undefined) {
        value = t;
        ed?.set(t);
      }
    });
    return () => ((gone = true), save(), ed?.destroy(), un.then((f) => f()));
  });
</script>

<div class="card" class:page>
  {#if !page}<h3>Scratchpad</h3>{/if}
  {#if page}
    <!-- svelte-ignore a11y_no_static_element_interactions (keys are for the editor inside) -->
    <div class="md" bind:this={host} onkeydown={(e) => e.key !== 'Escape' && e.stopPropagation()}></div>
  {:else}
    <textarea bind:this={area} bind:value {oninput} onblur={save} onkeydown={(e) => e.key !== 'Escape' && e.stopPropagation()}
      placeholder="Notes, snippets, anything…" spellcheck="false" aria-label={id === null ? 'Scratchpad' : 'Note'}></textarea>
  {/if}
  {#if error}<div class="error">{error}</div>{/if}
</div>

<style>
  .card {
    min-width: 0;
    padding: 10px 12px 12px;
    background: var(--card);
    box-shadow: inset 0 0 0 1px var(--edge);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .card.page { height: 100%; padding: 16px 20px; background: none; box-shadow: none; border-radius: 0; }
  h3 { margin: 0 0 4px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  textarea {
    font: 12.5px/1.45 'Cascadia Mono', Consolas, monospace; color: var(--text); background: var(--bg);
    border: 1px solid var(--border); border-radius: 8px; padding: 6px 9px; outline: none; resize: none; min-height: 0;
    height: calc(6 * 1.45em + 14px);
  }
  textarea:focus { border-color: var(--focus); }
  .md { flex: 1; min-height: 0; }
  .error { color: var(--red); font-size: 11px; }
</style>
