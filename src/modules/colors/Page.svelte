<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import Icon from '../../lib/Icon.svelte';
  import { hexToRgb, hslToRgb, rgbToHex, rgbToHsl, type Hsl, type Rgb } from './color';

  interface Saved {
    id: number;
    hex: string;
    name: string;
  }

  let colors = $state<string[]>([]);
  let saved = $state<Saved[]>([]);
  let copied = $state('');
  let error = $state('');
  // Editor: rgb and hsl are both state, each edited directly, so moving S/L at gray keeps the hue.
  let editing = $state<{ id: number | null } | null>(null);
  let rgb = $state<Rgb>({ r: 60, g: 207, b: 142 });
  let hsl = $state<Hsl>(rgbToHsl({ r: 60, g: 207, b: 142 }));
  let hexText = $state('#3CCF8E');
  let name = $state('');
  const hex = $derived(rgbToHex(rgb));

  const load = async () => {
    [colors, saved] = await Promise.all([invoke<string[]>('color_list'), invoke<Saved[]>('color_saved_list')]);
  };

  onMount(() => {
    load();
    const un = listen('colors-changed', load);
    return () => un.then((f) => f());
  });

  function open(h: string, id: number | null = null, n = '') {
    const c = hexToRgb(h);
    if (!c) return;
    setRgb(c);
    editing = { id };
    name = n;
    error = '';
  }

  function setRgb(c: Rgb) {
    rgb = c;
    hsl = rgbToHsl(c);
    hexText = rgbToHex(c);
  }
  function setHsl(h: Hsl) {
    hsl = h;
    rgb = hslToRgb(h);
    hexText = rgbToHex(rgb);
  }
  function onHex(v: string) {
    hexText = v;
    const c = hexToRgb(v);
    if (c) (rgb = c), (hsl = rgbToHsl(c));
  }

  async function copy(h: string, asRgb: boolean) {
    try {
      await invoke('color_copy', { hex: h, rgb: asRgb });
      const key = h + asRgb;
      copied = key;
      setTimeout(() => copied === key && (copied = ''), 1200);
    } catch (err) {
      error = String(err);
    }
  }

  async function save(asNew = false) {
    if (!editing) return;
    try {
      const id = await invoke<number>('color_save', { id: asNew ? null : editing.id, hex, name });
      editing = { id };
      error = '';
    } catch (err) {
      error = String(err);
    }
  }

  async function del(s: Saved) {
    await invoke('color_saved_delete', { id: s.id });
    if (editing?.id === s.id) editing = { id: null };
  }

  const num = (v: string, max: number) => Math.max(0, Math.min(max, Number(v) || 0));
  const channels = ['r', 'g', 'b'] as const;
  const hslParts = [['h', 360, 'H'], ['s', 100, 'S'], ['l', 100, 'L']] as const;
</script>

{#snippet copyButtons(h: string)}
  <button class="small" title="Copy {h}" onclick={() => copy(h, false)}>{copied === h + false ? 'Copied' : 'hex'}</button>
  <button class="small" title="Copy as rgb()" onclick={() => copy(h, true)}>{copied === h + true ? 'Copied' : 'rgb'}</button>
{/snippet}

<div class="page">
  <div class="bar">
    <button class="primary" onclick={() => invoke('color_start')}><Icon name="pipette" /> Pick a color</button>
    <button class="primary" onclick={() => open(editing ? hex : '#3CCF8E')}><Icon name="plus" /> New color</button>
  </div>
  {#if error}<div class="error">{error}</div>{/if}

  {#if editing}
    <section class="editor" aria-label="Color editor">
      <div class="preview" style:background={hex}></div>
      <div class="fields">
        <div class="line">
          <label>Hex <input class="hex" value={hexText} oninput={(e) => onHex(e.currentTarget.value)} spellcheck="false" maxlength="7" /></label>
          <label class="grow">Name <input bind:value={name} placeholder="optional" maxlength="100" /></label>
        </div>
        {#each channels as k (k)}
          <label class="slider">
            <span>{k.toUpperCase()}</span>
            <input type="range" min="0" max="255" value={rgb[k]} oninput={(e) => setRgb({ ...rgb, [k]: Number(e.currentTarget.value) })} aria-label={k.toUpperCase()} />
            <input type="number" min="0" max="255" value={rgb[k]} oninput={(e) => setRgb({ ...rgb, [k]: num(e.currentTarget.value, 255) })} aria-label="{k.toUpperCase()} value" />
          </label>
        {/each}
        {#each hslParts as [k, max, label] (k)}
          <label class="slider">
            <span>{label}</span>
            <input type="range" min="0" {max} value={Math.round(hsl[k])} oninput={(e) => setHsl({ ...hsl, [k]: Number(e.currentTarget.value) })} aria-label={label} />
            <input type="number" min="0" {max} value={Math.round(hsl[k])} oninput={(e) => setHsl({ ...hsl, [k]: num(e.currentTarget.value, max) })} aria-label="{label} value" />
          </label>
        {/each}
        <div class="line actions">
          <button class="primary" onclick={() => save()}><Icon name="save" /> {editing.id === null ? 'Save' : 'Save changes'}</button>
          {#if editing.id !== null}<button onclick={() => save(true)}>Save as new</button>{/if}
          {@render copyButtons(hex)}
          <span class="grow"></span>
          <button onclick={() => (editing = null)}>Close</button>
        </div>
      </div>
    </section>
  {/if}

  <h3><span class="grow">Saved</span></h3>
  <div class="grid">
    {#each saved as s (s.id)}
      <div class="item" class:sel={editing?.id === s.id}>
        <button class="swatch" style:background={s.hex} title="Edit {s.name || s.hex}" aria-label="Edit {s.name || s.hex}" onclick={() => open(s.hex, s.id, s.name)}></button>
        <span class="name ellipsis" title={s.name}>{s.name || s.hex}</span>
        <div class="meta">
          {@render copyButtons(s.hex)}
          <button class="small del" title="Delete" aria-label="Delete {s.name || s.hex}" onclick={() => del(s)}><Icon name="x" size={11} /></button>
        </div>
      </div>
    {:else}
      <div class="empty muted">Nothing saved yet. Open a color and press Save.</div>
    {/each}
  </div>

  <h3>
    <span class="grow">History</span>
    {#if colors.length}<button class="clear" onclick={() => invoke('color_clear')}>Clear</button>{/if}
  </h3>
  <div class="grid">
    {#each colors as c (c)}
      <div class="item">
        <button class="swatch" style:background={c} title="Edit {c}" aria-label="Edit {c}" onclick={() => open(c)}></button>
        <div class="meta">
          <span class="hex">{c}</span>
          <span>{@render copyButtons(c)}</span>
        </div>
      </div>
    {:else}
      <div class="empty muted">No colors yet. Pick one, or press the color hotkey (see Settings).</div>
    {/each}
  </div>
</div>

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px 20px; display: flex; flex-direction: column; gap: 4px; max-width: 720px; }
  .bar { display: flex; gap: 8px; }
  .primary { display: flex; align-items: center; gap: 6px; background: var(--card-sel); padding: 6px 14px; border: 1px solid var(--border); }
  .error { color: var(--red); font-size: 12px; padding: 4px 2px 0; }
  h3 { display: flex; align-items: center; margin: 14px 0 6px; font-size: 11px; letter-spacing: 0.12em; text-transform: uppercase; color: var(--muted); }
  .grow { flex: 1; min-width: 0; }
  .clear { font-size: 11px; letter-spacing: 0; text-transform: none; color: var(--muted); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(104px, 1fr)); gap: 10px; }
  .item { background: var(--card); border-radius: 9px; padding: 6px; display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .item.sel { background: var(--card-sel); }
  .swatch { height: 52px; border-radius: 6px; border: 1px solid var(--border); padding: 0; }
  .swatch:hover { outline: 2px solid var(--focus); outline-offset: 1px; }
  .name { font-size: 12px; padding: 0 2px; }
  .meta { display: flex; align-items: center; justify-content: space-between; padding: 0 2px; }
  .hex { font: 12px 'Cascadia Mono', Consolas, monospace; }
  .small { font-size: 11px; color: var(--muted); padding: 1px 5px; }
  .small:hover { color: var(--text); }
  .del { display: flex; margin-left: auto; }
  .del:hover { color: var(--red); }
  .empty { grid-column: 1 / -1; padding: 6px 2px; }

  .editor { display: flex; gap: 14px; margin-top: 10px; padding: 12px; background: var(--card); border-radius: 9px; }
  .preview { width: 120px; flex: none; border-radius: 8px; border: 1px solid var(--border); }
  .fields { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 6px; }
  .line { display: flex; align-items: center; gap: 10px; }
  .line label { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: 12px; }
  .line input { flex: 1; min-width: 0; padding: 4px 8px; }
  input.hex { flex: none; width: 90px; font: 12.5px 'Cascadia Mono', Consolas, monospace; }
  .slider { display: grid; grid-template-columns: 14px 1fr 58px; align-items: center; gap: 8px; color: var(--muted); font-size: 12px; }
  .slider input[type='range'] { width: 100%; accent-color: var(--focus); padding: 0; border: 0; background: none; }
  .slider input[type='number'] { padding: 2px 6px; }
  .actions { margin-top: 4px; gap: 6px; }
  .actions button:not(.primary):not(.small) { background: var(--card-sel); padding: 5px 10px; }
</style>
