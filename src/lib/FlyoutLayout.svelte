<script lang="ts">
  // The flyout's options (FL-2): which header buttons show, the icon size, the "Now playing" card, the island's
  // background (a swatch per style, drawn with the real gradients) with its stars, motion and glow. Shown in
  // Settings → Flyout and in the flyout's own edit sheet; `set` saves one field (each side has its own save path).
  // In the flyout (`inFlyout`) the Edit button isn't offered: switching it off there would lock the sheet away.
  import { BASES, dim, GLOW_LEVELS, hues, ISLAND_STYLES, scene, VEIL, type IslandStyle } from './island';
  import { enabled, HEADER_BUTTONS, headerButton, ICON_SIZES, type FlyoutField, type Settings } from './types';

  let { s, set, inFlyout = false }: { s: Settings; set: <F extends FlyoutField>(field: F, value: Settings[F]) => void; inFlyout?: boolean } = $props();
  const moduleOn = (id: string | null) => !id || enabled(s, id);
  const sfx = $derived(inFlyout ? '-sheet' : ''); // radio group names are per document
  const GLOWS = [['subtle', 'Subtle'], ['normal', 'Normal'], ['vivid', 'Vivid']] as const;
  // A cover's colours stand in for the cover styles' swatches.
  const SAMPLE = [[235, 72, 96], [250, 170, 50], [70, 110, 240]];
  function swatch(id: IslandStyle) {
    const level = s.island_glow ?? 'normal';
    const a = VEIL[level];
    const g =
      id === 'cover' ? SAMPLE.map((c) => dim(c, GLOW_LEVELS[level]))
      : id === 'blur' ? SAMPLE.map((c) => `rgb(${c.map((v) => Math.round(v * (1 - a) + 10 * a)).join(' ')})`)
      : hues(scene(id), level);
    const blob = (at: string, c: string, r: number) => `radial-gradient(circle at ${at}, ${c}, transparent ${r}%)`;
    return [blob('26% 28%', g[0], id === 'blur' ? 80 : 62), blob('80% 38%', g[1], id === 'blur' ? 75 : 58), blob('46% 90%', g[2], 60), BASES[scene(id)]].join(', ');
  }
  const styleName = $derived(ISLAND_STYLES.find(([id]) => id === s.island_style)?.[1] ?? 'Cover glow');
</script>

<div class="checks" role="group" aria-label="Header buttons">
  {#each HEADER_BUTTONS.filter(([id]) => !(inFlyout && id === 'edit')) as [id, label, mod] (id)}
    <label class="check">
      <input type="checkbox" checked={headerButton(s, id)} disabled={!moduleOn(mod)}
        onchange={(e) => set('flyout_buttons', { ...s.flyout_buttons, [id]: e.currentTarget.checked })} />
      <span>{label}</span>
    </label>
  {/each}
</div>
<span class="hint">Header buttons. A disabled module's button stays hidden.</span>
<div class="modes" role="radiogroup" aria-label="Header icon size">
  {#each ICON_SIZES as [px, label] (px)}
    <label class:on={s.flyout_icon_size === px}>
      <input type="radio" name="flyout_icon_size{sfx}" value={px} checked={s.flyout_icon_size === px} onchange={() => set('flyout_icon_size', px)} />
      {label}
    </label>
  {/each}
</div>
<span class="hint">Header icon size.</span>
<label class="check">
  <input type="checkbox" checked={s.flyout_media} disabled={!moduleOn('media')} onchange={(e) => set('flyout_media', e.currentTarget.checked)} />
  <span>Now playing card</span>
</label>
<span class="hint">Off: hover the island at the top for the track and its controls.</span>
<div class="styles" role="radiogroup" aria-label="Island background">
  {#each ISLAND_STYLES as [id, label] (id)}
    <label class="swatch" class:on={s.island_style === id} title={label}>
      <input type="radio" name="island_style{sfx}" value={id} aria-label={label} checked={s.island_style === id} onchange={() => set('island_style', id)} />
      <span style:background={swatch(id)}></span>
    </label>
  {/each}
</div>
<span class="hint">Island background: {styleName}.{s.island_style === 'cover' || s.island_style === 'blur' ? ' Without a cover: Night.' : ''}</span>
<div class="checks">
  <label class="check">
    <input type="checkbox" checked={s.island_stars} onchange={(e) => set('island_stars', e.currentTarget.checked)} />
    <span>Stars</span>
  </label>
  <label class="check">
    <input type="checkbox" checked={s.island_motion} onchange={(e) => set('island_motion', e.currentTarget.checked)} />
    <span>Motion</span>
  </label>
</div>
<div class="modes" role="radiogroup" aria-label="Island glow">
  {#each GLOWS as [id, label] (id)}
    <label class:on={s.island_glow === id}>
      <input type="radio" name="island_glow{sfx}" value={id} checked={s.island_glow === id} onchange={() => set('island_glow', id)} />
      {label}
    </label>
  {/each}
</div>
<span class="hint">Glow. Motion: the glows drift slowly while the island is open.</span>

<style>
  .checks { display: grid; grid-template-columns: 1fr 1fr; gap: 8px 12px; }
  .check { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .check > span { color: var(--text); font-size: 13px; }
  .check:has(input:disabled) > span { color: var(--muted); }
  .hint { margin: 0; color: var(--muted); font-size: 12px; }
  /* A segmented control (= Settings' color mode). */
  .modes { display: flex; padding: 2px; gap: 2px; border: 1px solid var(--border); border-radius: 8px; }
  .modes label { flex: 1; display: flex; justify-content: center; padding: 4px 0; border-radius: 6px; color: var(--muted); cursor: pointer; }
  .modes label:hover { color: var(--text); }
  .modes label.on { background: var(--card-sel); color: var(--text); }
  .modes input { position: absolute; opacity: 0; pointer-events: none; }
  .modes label:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 1px; }
  /* Island backgrounds: small round swatches, the selected one ringed. */
  .styles { display: flex; flex-wrap: wrap; gap: 8px; }
  .swatch { position: relative; display: grid; padding: 2px; border-radius: 50%; cursor: pointer; box-shadow: 0 0 0 1.5px transparent; transition: box-shadow 120ms ease-out; }
  .swatch > span { width: 26px; height: 26px; border-radius: 50%; box-shadow: inset 0 0 0 1px rgb(255 255 255 / 0.12), 0 1px 3px rgb(0 0 0 / 0.25); }
  .swatch:hover { box-shadow: 0 0 0 1.5px var(--border); }
  .swatch.on { box-shadow: 0 0 0 2px var(--text); }
  .swatch input { position: absolute; opacity: 0; pointer-events: none; }
  .swatch:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
