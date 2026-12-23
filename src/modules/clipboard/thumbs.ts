// Thumbnails of image clips (CB-9): asked for once a row is on screen, kept by id (the newest ones), and asked again when
// Rust says a clip's was just made.
import { invoke } from '../../lib/ipc';
import { listen } from '@tauri-apps/api/event';

const KEEP = 200;
const cache = new Map<number, Blob>();
const rows = new Map<Element, () => void>();
const missing = new Map<number, Set<() => void>>(); // on screen, no thumbnail yet
let seen: IntersectionObserver | undefined;

/** Calls `got` with the thumbnail's URL once `el` has been on screen and there is one. Returns the cleanup. */
export function watchThumb(el: Element, id: number, got: (url: string) => void): () => void {
  if (!seen) {
    seen = new IntersectionObserver((es) => es.forEach((e) => e.isIntersecting && rows.get(e.target)?.()));
    listen<number>('clip-image', (e) => missing.get(e.payload)?.forEach((load) => load()));
  }
  let url: string | null = null;
  let gone = false;
  const forget = () => {
    const s = missing.get(id);
    if (s?.delete(load) && !s.size) missing.delete(id);
  };
  async function load() {
    seen!.unobserve(el);
    let blob = cache.get(id);
    if (!blob) {
      if (!missing.has(id)) missing.set(id, new Set());
      missing.get(id)!.add(load); // before asking: the event may come while the question is on its way
      const buf = await invoke<ArrayBuffer | number[]>('clip_thumb', { id }).catch(() => null);
      if (gone || url || !buf) return;
      forget();
      blob = new Blob([new Uint8Array(buf)], { type: 'image/png' });
      cache.set(id, blob);
      if (cache.size > KEEP) cache.delete(cache.keys().next().value!);
    }
    got((url = URL.createObjectURL(blob)));
  }
  rows.set(el, load);
  if (cache.has(id)) load(); // at once: no glyph first
  else seen.observe(el);
  return () => {
    gone = true;
    seen!.unobserve(el);
    rows.delete(el);
    forget();
    if (url) URL.revokeObjectURL(url);
  };
}
