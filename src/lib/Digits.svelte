<script lang="ts">
  // Countdown / code text whose changed characters flip like a split-flap board (styles: .flap in app.css).
  // A character re-mounts (and animates) only when it changes; positions are counted from the right, so
  // "10:00" -> "9:59" compares the right digits. The flap layers are dropped when they land: nothing stays composited.
  let { text }: { text: string } = $props();

  let shown = '';
  let before = ''; // the text before the current one (plain locals: only to compute the pairs)
  const chars = $derived.by(() => {
    if (text !== shown) [before, shown] = [shown, text];
    const a = [...text];
    const b = [...before];
    const pad = b.length - a.length;
    return a.map((c, i) => ({ c, old: b[i + pad] ?? '', key: `${a.length - i}:${c}` }));
  });

  const landed = (node: HTMLElement) => {
    const off = (e: AnimationEvent) => e.target === node && (node.style.display = 'none');
    node.addEventListener('animationend', off);
    return { destroy: () => node.removeEventListener('animationend', off) };
  };
</script>

{#each chars as { c, old, key } (key)}
  {#if old && old !== c}
    <span class="flap"><span class="ch hold">{c}</span><span class="fl" aria-hidden="true" use:landed><span class="up">{c}</span><span
          class="low">{old}</span><span class="top">{old}</span><span class="bot">{c}</span></span></span>
  {:else}
    <span class="flap"><span class="ch">{c}</span></span>
  {/if}
{/each}
