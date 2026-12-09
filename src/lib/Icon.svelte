<script lang="ts" module>
  // In-app glyphs: Fluent UI System Icons (MIT, Microsoft), regular style (names: lib/icons.ts). Microsoft draws each
  // icon for a few pixel grids (16, 20, 24…); only the icons listed here are bundled, in all their sizes.
  import { icons, nearest, type IconName } from './icons';

  const files = import.meta.glob<string>('/node_modules/@fluentui/svg-icons/icons/{add,arrow_clockwise,arrow_download,arrow_swap,book_open,checkmark,clipboard,clock,clock_alarm,code,color,copy,dismiss,document_copy,document_text,drink_coffee,edit,eye_off,eyedropper,folder,grid,image,info,key,layout_column_two,mail,music_note_2,next,notebook,open,options,panel_left_contract,panel_left_expand,pause,pin,play,previous,re_order_dots_vertical,rectangle_landscape,save,scan_text,settings,shield_task,text_align_left}_{10,12,16,20,24,28,32,48}_regular.svg', {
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
  // Crisp at any scaling: drawn at one of the icon's design sizes, 1 SVG unit = 1 device pixel, never scaled, so the CSS
  // box is grid/dpr, a whole number of device pixels, and may be a little off `size` (12 at 125 % → the 16 grid, 12.8 px).
  const dpr = $derived(devicePixelRatio.current ?? 1);
  const byGrid = $derived(grids[icons[name]]);
  const grid = $derived(nearest(Object.keys(byGrid).map(Number), size * dpr));
</script>

<svg xmlns="http://www.w3.org/2000/svg" width={grid / dpr} height={grid / dpr} viewBox="0 0 {grid} {grid}" fill="currentColor"
  aria-hidden="true">{@html byGrid[grid]}</svg>

<style>
  /* Next to text outside a flex row: roughly centred on capitals (a 16 px icon beside 13 px text). */
  svg { flex-shrink: 0; vertical-align: -0.25em; }
</style>
