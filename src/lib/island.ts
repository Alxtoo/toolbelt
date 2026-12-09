// The flyout's "island" pill (lib/Island.svelte): which one thing it shows. Pure, tested by scripts/island.test.mjs.
// Priority, highest first: a fired timer or alarm (until dismissed) > a valid verification code > the next running
// timer > the playing track. Only types are imported, so node can run it without Tauri.
import type { Code } from '../modules/mail/types';
import type { NowPlaying } from '../modules/media/types';
import type { Timer } from '../modules/timers/types';

export interface IslandItem {
  kind: 'alarm' | 'code' | 'timer' | 'media';
  key: string; // a new key springs the pill open for a few seconds
  view: string; // main-window page a click opens
  short: string; // compact text
  long: string; // expanded text
  timer?: Timer; // alarm / timer: the one shown (the expanded island's controls act on it)
  code?: Code; // code: the one shown
}

const TTL_MS = 10 * 60_000; // = mail/types.ts (not imported: it pulls in Tauri)

function countdown(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor(s / 60) % 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${mm.padStart(2, '0')}:${ss}` : `${mm}:${ss}`;
}

const label = (t: Timer) => t.label || (t.kind === 'alarm' ? 'Alarm' : 'Timer');

export function pick(timers: Timer[], codes: Code[], np: NowPlaying | null, now: number): IslandItem | null {
  const fired = timers.find((t) => t.state === 'fired');
  if (fired) return { kind: 'alarm', key: `alarm:${fired.id}`, view: 'timers', short: label(fired), long: `${label(fired)} · done`, timer: fired };
  const code = codes.find((c) => c.code !== '' && now - c.at < TTL_MS);
  if (code) return { kind: 'code', key: `code:${code.at}`, view: 'mail', short: 'Code', long: `Code · ${code.sender}`, code };
  const elapsed = performance.now();
  const remaining = (t: Timer) => t.kind === 'timer' && t.elapsed_due !== undefined ? t.elapsed_due - elapsed : t.due_at - now;
  const next = timers.filter((t) => t.state === 'active').sort((a, b) => remaining(a) - remaining(b))[0];
  if (next) {
    const left = countdown(remaining(next));
    return { kind: 'timer', key: `timer:${next.id}`, view: 'timers', short: left, long: `${label(next)} · ${left}`, timer: next };
  }
  if (np?.playing && (np.title || np.app)) {
    const title = np.title || np.app;
    return { kind: 'media', key: `media:${np.id}:${title}:${np.artist}`, view: 'media', short: title, long: np.artist ? `${title} — ${np.artist}` : title };
  }
  return null;
}

// The expanded island's "night glass" glows (Island.svelte): two or three colours, dark enough that white text and
// the muted secondary text keep WCAG AA over them. `glows(pixels)` takes a small cover's RGBA pixels (canvas
// getImageData) and returns its dominant colours; without a cover the island uses NIGHT.
export const GLOW_MAX = 0.07; // relative luminance ceiling of a glow (muted #c3c7d1 on it: ≥ 5:1)
const lin = (c: number) => ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const srgb = (l: number) => Math.round(255 * (l <= 0.0031308 ? l * 12.92 : 1.055 * l ** (1 / 2.4) - 0.055));
export const luminance = ([r, g, b]: number[]) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);

/** The colour scaled down in linear light (same hue and saturation) until its luminance is at most GLOW_MAX. */
export function dim(rgb: number[]): string {
  const k = Math.min(1, GLOW_MAX / Math.max(luminance(rgb), 1e-6));
  return `rgb(${rgb.map((c) => Math.min(255, srgb(lin(c) * k))).join(' ')})`;
}

export const NIGHT = [dim([109, 74, 255]), dim([47, 107, 255]), dim([20, 184, 166])]; // violet, blue, teal

export function glows(px: ArrayLike<number>): string[] {
  // Buckets of 3 bits per channel; a bucket's weight favours colourful, not-too-dark pixels.
  const b = new Map<number, { n: number; w: number; r: number; g: number; bl: number }>();
  for (let i = 0; i + 3 < px.length; i += 4) {
    const [r, g, bl, a] = [px[i], px[i + 1], px[i + 2], px[i + 3]];
    if (a < 128) continue;
    const max = Math.max(r, g, bl), min = Math.min(r, g, bl);
    if (max < 24) continue; // near black: the base already is
    const key = ((r >> 5) << 6) | ((g >> 5) << 3) | (bl >> 5);
    const e = b.get(key) ?? { n: 0, w: 0, r: 0, g: 0, bl: 0 };
    e.n++; e.w += 0.25 + (max - min) / max; e.r += r; e.g += g; e.bl += bl;
    b.set(key, e);
  }
  const picked: number[][] = [];
  for (const e of [...b.values()].sort((x, y) => y.w - x.w)) {
    const c = [e.r / e.n, e.g / e.n, e.bl / e.n];
    if (picked.every((p) => Math.hypot(p[0] - c[0], p[1] - c[1], p[2] - c[2]) > 60)) picked.push(c);
    if (picked.length === 3) break;
  }
  if (!picked.length) return NIGHT;
  return [...picked.map(dim), ...NIGHT].slice(0, 3); // a single-colour cover keeps some night around it
}
