<script lang="ts">
  // Scratchpad: one note, autosaved 500 ms after typing stops. `page` = the full-height main-window page.
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';

  let { page = false }: { page?: boolean } = $props();
  let text = $state('');
  let error = $state('');
  let area = $state<HTMLTextAreaElement>();
  let timer: number | undefined;

  async function save() {
    if (timer === undefined) return;
    clearTimeout(timer);
    timer = undefined;
    try {
      await invoke('scratch_set', { text });
      error = '';
    } catch (err) {
      error = String(err);
    }
  }

  function oninput() {
    clearTimeout(timer);
    timer = window.setTimeout(save, 500);
  }

  onMount(() => {
    invoke<string>('scratch_get').then((t) => (text = t));
    // Edits from the other surface; never overwrite what is being typed here.
    const un = listen<string>('scratch-changed', (e) => {
      if (document.activeElement !== area && timer === undefined) text = e.payload;
    });
    return () => (save(), un.then((f) => f()));
  });
</script>

<div class="card" class:page>
  {#if !page}<h3>Scratchpad</h3>{/if}
  <textarea bind:this={area} bind:value={text} {oninput} onblur={save} onkeydown={(e) => e.key !== 'Escape' && e.stopPropagation()}
    placeholder="Notes, snippets, anything…" spellcheck="false" aria-label="Scratchpad"></textarea>
  {#if error}<div class="error">{error}</div>{/if}
</div>

<style>
  .card {
    position: relative;
    min-width: 0;
    padding: 10px 12px 12px 15px;
    background: var(--card);
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .card::before {
    content: '';
    position: absolute;
    left: 0; top: 7px; bottom: 7px;
    width: 3px;
    border-radius: 2px;
    background: var(--grey);
  }
  .card.page { height: 100%; padding: 16px 20px; background: none; border-radius: 0; }
  .card.page::before { display: none; }
  h3 { margin: 0 0 4px; font-size: 10.5px; font-weight: 400; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  textarea {
    font: 12.5px/1.45 'Cascadia Mono', Consolas, monospace; color: var(--text); background: var(--bg);
    border: 1px solid var(--border); border-radius: 8px; padding: 6px 9px; outline: none; resize: none; min-height: 0;
    height: calc(6 * 1.45em + 14px);
  }
  textarea:focus { border-color: var(--focus); }
  .page textarea { flex: 1; height: auto; padding: 10px 12px; font-size: 13px; }
  .error { color: var(--red); font-size: 11px; }
</style>
