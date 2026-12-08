<script lang="ts">
  // In-app glyphs: Lucide (ISC). Only the drawing data of the icons listed here is bundled (`__iconData`, which the
  // package exposes only inside each icon module), so they can be hinted per size (lib/hint.ts).
  import { devicePixelRatio } from 'svelte/reactivity/window';
  import { hint, type IconNode } from './hint';

  const data = import.meta.glob<{ node: IconNode }>('/node_modules/@lucide/svelte/dist/icons/{alarm-clock,arrow-left-right,book-open,check,clipboard,clock,code,coffee,columns-2,copy,download,eighth-notes,external-link,eye-off,file-text,files,folder,grip-vertical,image,info,key-round,layout-dashboard,mail,notebook-pen,palette,panel-left-close,panel-left-open,pause,pencil,pin,pipette,play,plus,rectangle-horizontal,refresh-cw,save,scan-text,settings,shield-check,skip-back,skip-forward,sliders-horizontal,text-align-start,x}.svelte', {
    import: '__iconData',
    eager: true,
  });
  // name -> Lucide icon file
  const icons = {
    text: 'text-align-start',
    html: 'code',
    files: 'files',
    image: 'image',
    pin: 'pin',
    gear: 'settings',
    open: 'external-link',
    x: 'x',
    copy: 'copy',
    plus: 'plus',
    edit: 'pencil',
    folder: 'folder',
    clock: 'clock',
    mail: 'mail',
    'key-round': 'key-round',
    'shield-check': 'shield-check',
    music: 'eighth-notes',
    play: 'play',
    pause: 'pause',
    prev: 'skip-back',
    next: 'skip-forward',
    clipboard: 'clipboard',
    overview: 'layout-dashboard',
    coffee: 'coffee',
    'scan-text': 'scan-text',
    pipette: 'pipette',
    notebook: 'notebook-pen',
    palette: 'palette',
    convert: 'arrow-left-right',
    download: 'download',
    refresh: 'refresh-cw',
    'nav-close': 'panel-left-close',
    'nav-open': 'panel-left-open',
    save: 'save',
    note: 'file-text',
    alarm: 'alarm-clock',
    book: 'book-open',
    check: 'check',
    grip: 'grip-vertical',
    hide: 'eye-off',
    half: 'columns-2',
    full: 'rectangle-horizontal',
    customize: 'sliders-horizontal',
    info: 'info',
  };
  let { name, size = 14 }: { name: keyof typeof icons; size?: number } = $props();
  // Crisp at any scaling (100 %, 125 %, 150 %…): the box is a whole number of device pixels, the stroke a whole number
  // of device pixels, and the icon's points are hinted onto the device grid (lib/hint.ts): Lucide's 24-unit grid with
  // 2-unit strokes otherwise puts most edges between pixels (soft edges; ~60 % of inked pixels partial at 125 %, ~40 %
  // hinted).
  const dpr = $derived(devicePixelRatio.current ?? 1);
  const px = $derived(Math.round(size * dpr));
  const w = $derived(Math.max(1, Math.round(px / 12))); // stroke, device px
  const nodes = $derived.by(() => {
    const n = data[`/node_modules/@lucide/svelte/dist/icons/${icons[name]}.svelte`].node;
    try {
      return hint(n, px, w);
    } catch {
      return n; // unexpected path data: draw it unhinted
    }
  });
</script>

<svg xmlns="http://www.w3.org/2000/svg" width={px / dpr} height={px / dpr} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  stroke-width={(w * 24) / px} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#each nodes as [tag, attrs]}<svelte:element this={tag} {...attrs} />{/each}
</svg>
