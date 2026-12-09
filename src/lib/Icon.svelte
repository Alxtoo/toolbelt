<script lang="ts" module>
  // In-app glyphs: Fluent UI System Icons (MIT, Microsoft), regular style (names: lib/icons.ts). Microsoft draws each
  // icon for a few pixel grids; only the icons listed here are bundled. Only 16 / 20 / 24 (which every icon has) and 48
  // (big placeholders): 10, 12, 28 and 32 exist for some icons only, and a row mixing them looked uneven.
  import { icons, nearest, type IconName } from './icons';

  const files = import.meta.glob<string>('/node_modules/@fluentui/svg-icons/icons/{add,arrow_clockwise,arrow_download,arrow_swap,book_open,checkmark,clipboard,clock,clock_alarm,code,color,copy,dismiss,document_copy,document_text,drink_coffee,edit,eye_off,eyedropper,folder,grid,image,info,key,layout_column_two,mail,music_note_2,next,notebook,open,options,panel_left_contract,panel_left_expand,pause,pin,play,previous,re_order_dots_vertical,rectangle_landscape,save,scan_text,settings,shield_task,text_align_left}_{16,20,24,48}_regular.svg', {
    query: '?raw',
    import: 'default',
    eager: true,
  });
  // base name -> design size -> inner SVG markup (the paths; the outer <svg> is ours)
  const grids: Record<string, Record<number, string>> = {};
  for (const [path, svg] of Object.entries(files)) {
    const m = path.match(/\/([a-z0-9_]+)_(\d+)_regular\.svg$/);
    if (m) (grids[m[1]] ??= {})[+m[2]] = svg.slice(svg.indexOf('>') + 1, svg.lastIndexOf('</svg>'));
  }
</script>

<script lang="ts">
  import { devicePixelRatio } from 'svelte/reactivity/window';

  let { name, size = 16 }: { name: IconName; size?: number } = $props();
  // Crisp at any scaling: drawn at one of the icon's design sizes, 1 SVG unit = 1 device pixel, never scaled. The box is
  // `size` rounded to whole device px (so labels line up whatever the grid), the drawing centred in it by whole device px
  // and allowed to spill over a little (12 at 100 % → the 16 grid, 2 px past each side).
  const dpr = $derived(devicePixelRatio.current ?? 1);
  const byGrid = $derived(grids[icons[name]]);
  const box = $derived(Math.max(1, Math.round(size * dpr)));
  const grid = $derived(nearest(Object.keys(byGrid).map(Number), box));
  const off = $derived(Math.floor((grid - box) / 2));
</script>

<svg xmlns="http://www.w3.org/2000/svg" width={box / dpr} height={box / dpr} viewBox="{off} {off} {box} {box}" fill="currentColor"
  aria-hidden="true">{@html byGrid[grid]}</svg>

<style>
  /* Next to text outside a flex row: roughly centred on capitals (a 16 px icon beside 13 px text). */
  svg { flex-shrink: 0; vertical-align: -0.25em; overflow: visible; }
</style>
