<script lang="ts">
  // Draggable column divider for a CSS grid: put it in its own (auto-width) column next to the pane it sizes.
  // `size` is that pane's width in px, clamped to min..max and persisted under `id`. Double-click resets it;
  // ←/→ move it by 16 px. `after`: the pane is right of the splitter (dragging right makes it smaller).
  import { load, save } from './persist';

  let {
    size = $bindable(0),
    id,
    def,
    min,
    max,
    after = false,
    label = 'Resize',
  }: { size?: number; id: string; def: number; min: number; max: number; after?: boolean; label?: string } = $props();

  // svelte-ignore state_referenced_locally
  const key = `split.${id}`; // id is fixed per splitter
  const clamp = (v: number) => Math.round(Math.min(max, Math.max(min, v)));
  // svelte-ignore state_referenced_locally
  size = clamp(load(key, def)); // restore once, at mount

  function set(v: number, persist = true) {
    size = clamp(v);
    if (persist) save(key, size);
  }

  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0) return;
    const el = e.currentTarget as HTMLElement;
    const [x0, s0, dir] = [e.clientX, size, after ? -1 : 1];
    el.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => set(s0 + (m.clientX - x0) * dir, false);
    const up = () => {
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('lostpointercapture', up);
      save(key, size);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('lostpointercapture', up);
    e.preventDefault(); // no text selection while dragging
  }

  function onkeydown(e: KeyboardEvent) {
    const d = e.key === 'ArrowLeft' ? -16 : e.key === 'ArrowRight' ? 16 : 0;
    if (!d) return;
    e.preventDefault();
    e.stopPropagation(); // keep arrows away from page list shortcuts
    set(size + d * (after ? -1 : 1));
  }
</script>

<!-- A focusable separator is the ARIA window-splitter pattern; the linter doesn't know it's interactive. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="split"
  role="separator"
  aria-orientation="vertical"
  aria-label={label}
  aria-valuenow={size}
  aria-valuemin={min}
  aria-valuemax={max}
  tabindex="0"
  title="Drag to resize · double-click to reset"
  {onpointerdown}
  ondblclick={() => set(def)}
  {onkeydown}
></div>

<style>
  .split { width: 7px; margin: 0 -3px; cursor: col-resize; position: relative; z-index: 1; touch-action: none; }
  .split::after { content: ''; position: absolute; left: 3px; top: 0; bottom: 0; width: 1px; background: var(--border); transition: background var(--fast); }
  .split:hover::after, .split:focus-visible::after, .split:active::after { background: var(--focus); width: 2px; left: 2.5px; }
  .split:focus-visible { outline: none; }
</style>
