<script lang="ts">
  import { fmt, position, seek, type NowPlaying } from './types';

  // The track's progress bar. Seekable (MD-3) when the player allows it: click or drag, the seek is sent on release.
  // Browsers keep the plain bar (`can_seek` is always false for them).
  let { np, now, onerror }: { np: NowPlaying; now: number; onerror: (msg: string) => void } = $props();
  const t = $derived(np.timeline!);
  let held = $state<number | null>(null); // ms under the thumb while the pointer is down
  let sent = $state<number | null>(null); // ms asked for, until the player reports its new position
  let hover = $state<number | null>(null); // ms under the pointer
  let sentTimer: number | undefined;
  const pos = $derived(held ?? sent ?? position(t, np.playing, now));
  const pct = (ms: number) => (t.duration > 0 ? Math.min(100, (ms / t.duration) * 100) : 0);

  $effect(() => {
    np.timeline; // the player's next report replaces the asked-for position
    sent = null;
  });

  function commit(ms: number) {
    held = null;
    sent = ms;
    clearTimeout(sentTimer);
    sentTimer = window.setTimeout(() => (sent = null), 2500); // a player that never reports back
    seek(np.id, ms).catch((e) => ((sent = null), onerror(String(e))));
  }

  function onpointermove(e: PointerEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    hover = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) * t.duration;
  }
  const tip = $derived(held ?? hover);
</script>

{#if np.can_seek}
  <div class="seek">
    <div class="bar"><span class:now={held !== null || sent !== null} style:width="{pct(pos)}%"></span></div>
    <input type="range" min="0" max={t.duration} step="1000" value={pos} aria-label="Seek" aria-valuetext="{fmt(pos)} of {fmt(t.duration)}"
      oninput={(e) => (held = +e.currentTarget.value)} onchange={(e) => commit(+e.currentTarget.value)} {onpointermove} onpointerleave={() => (hover = null)} />
    {#if tip !== null}<span class="tip" style:left="clamp(36px, {pct(tip)}%, calc(100% - 36px))">{fmt(tip)} / {fmt(t.duration)}</span>{/if}
  </div>
{:else}
  <div class="bar plain"><span style:width="{pct(pos)}%"></span></div>
{/if}

<style>
  /* Calm on purpose: the neutral foreground (--ink) at low alpha on a faint track, no glow. It thickens on hover (with the handle) so
     seeking stays discoverable. */
  .bar { height: 2px; border-radius: 2px; background: rgb(var(--ink) / 0.08); transition: height var(--fast); }
  .bar.plain { margin-top: 7px; }
  .bar span { display: block; height: 100%; border-radius: 2px; background: rgb(var(--ink) / 0.45); transition: width 1s linear, background var(--fast); }
  .bar span.now { transition: none; }
  .seek { position: relative; margin-top: 2px; height: 13px; display: flex; flex-direction: column; justify-content: center; }
  .seek:hover .bar { height: 4px; }
  .seek:hover .bar span { background: rgb(var(--ink) / 0.7); }
  input {
    position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; padding: 0;
    appearance: none; background: transparent; border: 0; border-radius: 0; cursor: pointer;
  }
  input::-webkit-slider-runnable-track { height: 100%; background: transparent; }
  input::-webkit-slider-thumb {
    appearance: none; width: 10px; height: 10px; margin-top: 1.5px; border-radius: 50%;
    background: var(--text); opacity: 0; transition: opacity var(--fast);
  }
  .seek:hover input::-webkit-slider-thumb, input:focus-visible::-webkit-slider-thumb { opacity: 1; }
  .tip {
    position: absolute; bottom: 14px; transform: translateX(-50%); padding: 1px 6px; border-radius: var(--r-xs); pointer-events: none;
    background: var(--tip); color: var(--text); font-size: var(--fs-xs); font-variant-numeric: tabular-nums; white-space: nowrap;
  }
</style>
