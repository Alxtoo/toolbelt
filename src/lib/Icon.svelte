<script lang="ts" module>
  // In-app glyphs: Lucide (ISC), drawn as plain smooth vectors (like a PDF viewer would) with Lucide's own 2-unit
  // stroke. Only the drawing data of the icons named in lib/icons.ts is bundled (`__iconData`, which the package exposes
  // only inside each icon module).
  import { icons, type IconName } from './icons';

  type IconNode = [string, Record<string, string>][];
  const data = import.meta.glob<{ node: IconNode }>('/node_modules/@lucide/svelte/dist/icons/{alarm-clock,arrow-left-right,book-open,check,clipboard,clock,code,coffee,columns-2,copy,download,eighth-notes,external-link,eye-off,file-text,files,folder,grip-vertical,image,info,key-round,layout-dashboard,mail,notebook-pen,palette,panel-left-close,panel-left-open,pause,pencil,pin,pipette,play,plus,rectangle-horizontal,refresh-cw,save,scan-text,settings,shield-check,skip-back,skip-forward,sliders-horizontal,text-align-start,volume-1,volume-2,volume-x,x}.svelte', {
    import: '__iconData',
    eager: true,
  });
</script>

<script lang="ts">
  import { devicePixelRatio } from 'svelte/reactivity/window';

  let { name, size = 16 }: { name: IconName; size?: number } = $props();
  // The box is a whole number of device pixels, so the icon doesn't start between two pixels.
  const dpr = $derived(devicePixelRatio.current ?? 1);
  const css = $derived(Math.max(1, Math.round(size * dpr)) / dpr);
  const nodes = $derived(data[`/node_modules/@lucide/svelte/dist/icons/${icons[name]}.svelte`].node);
</script>

<svg xmlns="http://www.w3.org/2000/svg" width={css} height={css} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
  stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#each nodes as [tag, attrs]}<svelte:element this={tag} {...attrs} />{/each}
</svg>

<style>
  /* Next to text outside a flex row: roughly centred on capitals (a 16 px icon beside 13 px text). */
  svg { flex-shrink: 0; vertical-align: -0.25em; }
</style>
