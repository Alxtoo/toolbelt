<script lang="ts">
  // One line of text; while `run` is on and it is wider than its box, it scrolls (marquee): left at 30 px/s after a
  // 1 s pause, holds 1 s, returns three times as fast, looping. A CSS transform animation whose pauses are stops of
  // a linear() easing computed from the measured overflow, so their length doesn't depend on the distance. None with
  // reduced motion (ellipsis instead) or in a hidden window. Used by the flyout island (pill and expanded card).
  let { text, run = true }: { text: string; run?: boolean } = $props();
  let box = $state<HTMLElement>();
  let inner = $state<HTMLElement>();
  let boxW = $state(0);
  let shift = $state(0);
  $effect(() => {
    void text, boxW; // re-measure when either changes; offsetWidth ignores the running transform
    shift = inner && box ? Math.max(0, inner.offsetWidth - box.clientWidth) : 0;
  });
  const scrolling = $derived(run && shift > 1);
  const timing = $derived.by(() => {
    const p = 1000, s = (shift / 30) * 1000, r = s / 3, t = 2 * p + s + r;
    const at = (ms: number) => `${((ms / t) * 100).toFixed(2)}%`;
    return { dur: `${Math.round(t)}ms`, ease: `linear(0, 0 ${at(p)}, 1 ${at(p + s)}, 1 ${at(2 * p + s)}, 0)` };
  });
</script>

<span class="marquee" class:scrolling bind:this={box} bind:clientWidth={boxW} style:--shift="-{shift}px" style:--dur={timing.dur} style:--ease={timing.ease}>
  <span class="run" bind:this={inner}>{text}</span>
</span>

<style>
  .marquee { display: block; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  @keyframes marquee {
    to { transform: translateX(var(--shift)); }
  }
  @media (prefers-reduced-motion: no-preference) {
    /* Otherwise (and in a hidden window) the text keeps its ellipsis. */
    .scrolling { text-overflow: clip; }
    .scrolling .run { display: inline-block; animation: marquee var(--dur) var(--ease) infinite; }
    :global(:root[data-hidden]) .scrolling .run { animation: none; }
  }
</style>
