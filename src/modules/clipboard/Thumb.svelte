<script lang="ts">
  // A clip's glyph in a list, or its thumbnail for an image (CB-9). The box has one size whatever the kind, so titles
  // line up and nothing moves when a thumbnail arrives.
  import Icon from '../../lib/Icon.svelte';
  import { watchThumb } from './thumbs';
  import type { Clip } from './types';

  let { clip, big = false }: { clip: Pick<Clip, 'id' | 'kind'>; big?: boolean } = $props();
  let box: HTMLSpanElement;
  let url = $state<string | null>(null);

  const [id, image] = $derived([clip.id, clip.kind === 'image']);
  $effect(() => {
    url = null;
    if (image) return watchThumb(box, id, (u) => (url = u));
  });
</script>

<span class="thumb" class:big bind:this={box}>
  {#if url}<img src={url} alt="" draggable="false" onerror={() => (url = null)} />{:else}<Icon name={clip.kind} size={big ? 20 : 16} />{/if}
</span>

<style>
  /* Dense rows: the negative margin keeps their height that of a line of text. */
  .thumb { flex: none; display: grid; place-items: center; width: 28px; height: 20px; margin: -2px 0; color: var(--muted); }
  .thumb.big { width: 40px; height: 30px; margin: 0; }
  img { width: 100%; height: 100%; object-fit: cover; border-radius: var(--r-xs); box-shadow: 0 0 0 1px rgb(var(--ink) / 0.12); }
</style>
