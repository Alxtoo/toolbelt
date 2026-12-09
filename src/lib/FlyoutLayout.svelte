<script lang="ts">
  // The flyout's header options (FL-2): which buttons show, the icon size, the "Now playing" card. Shown in
  // Settings → Flyout and in the flyout's own edit sheet; `set` saves one field (each side has its own save path).
  // In the flyout (`inFlyout`) the Edit button isn't offered: switching it off there would lock the sheet away.
  import { enabled, HEADER_BUTTONS, headerButton, ICON_SIZES, type Settings } from './types';

  type Field = 'flyout_buttons' | 'flyout_icon_size' | 'flyout_media';
  let { s, set, inFlyout = false }: { s: Settings; set: (field: Field, value: Settings[Field]) => void; inFlyout?: boolean } = $props();
  const moduleOn = (id: string | null) => !id || enabled(s, id);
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
      <input type="radio" name="flyout_icon_size{inFlyout ? '-sheet' : ''}" value={px} checked={s.flyout_icon_size === px} onchange={() => set('flyout_icon_size', px)} />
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
</style>
