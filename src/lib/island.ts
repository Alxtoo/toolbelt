// The flyout's "island" pill (lib/Island.svelte): which one thing it shows. Pure, tested by scripts/island.test.mjs.
// Priority, highest first: a fired timer or alarm (until dismissed) > a valid verification code > the next running
// timer (a repeating alarm: in its last hour only) > the playing track. Only types are imported, so node can run it without Tauri.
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
  // A repeating alarm always waits for its next day: it would hide the track all day long.
  const next = timers.filter((t) => t.state === 'active' && (!t.repeat_days || remaining(t) <= 3_600_000)).sort((a, b) => remaining(a) - remaining(b))[0];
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

// The expanded island's glows (Island.svelte): three colours, dark enough that white text and the muted secondary text
// keep WCAG AA over the brightest spot (a glow's centre under the glass sheen, SHEEN). `glows(pixels)` takes a small
// cover's RGBA pixels (canvas getImageData) and returns its dominant colours; without a cover the island uses the
// style's own hues (`hues`).
export const GLOW_MAX = 0.06; // relative luminance ceiling of a glow at Normal (muted #c3c7d1 over it + sheen: ≥ 4.5:1)
/** Glow intensity (FL-2 `island_glow`) -> luminance ceiling. Vivid is as bright as AA allows. */
export const GLOW_LEVELS = { subtle: 0.032, normal: GLOW_MAX, vivid: 0.066 } as const;
export type GlowLevel = keyof typeof GLOW_LEVELS;
/** The sheen's alpha at the island's top (white over everything: `.glass::before` in Island.svelte). */
export const SHEEN = 0.05;
/** Blurred cover: the dark veil's alpha over the image (`.veil`), per intensity; white image areas stay AA under it. */
export const VEIL = { subtle: 0.84, normal: 0.79, vivid: 0.77 } as const;
export const MUTED = [195, 199, 209]; // the bubble's muted text (#c3c7d1)

const lin = (c: number) => ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const srgb = (l: number) => Math.round(255 * (l <= 0.0031308 ? l * 12.92 : 1.055 * l ** (1 / 2.4) - 0.055));
export const luminance = ([r, g, b]: number[]) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);

/** The colour scaled down in linear light (same hue and saturation) until its luminance is at most `max`. */
export function dim(rgb: number[], max: number = GLOW_MAX): string {
  const k = Math.min(1, max / Math.max(luminance(rgb), 1e-6));
  return `rgb(${rgb.map((c) => Math.min(255, srgb(lin(c) * k))).join(' ')})`;
}

/** Island background styles (FL-2 `island_style`): id, label. `cover` and `blur` need a track's cover, else Night. */
export const ISLAND_STYLES = [
  ['cover', 'Cover glow'],
  ['blur', 'Blurred cover'],
  ['night', 'Night'],
  ['aurora', 'Aurora'],
  ['sunset', 'Sunset'],
  ['ocean', 'Ocean'],
  ['mono', 'Mono glass'],
] as const;
export type IslandStyle = (typeof ISLAND_STYLES)[number][0];
type Scene = 'night' | 'aurora' | 'sunset' | 'ocean' | 'mono';
/** The scene a style draws: its own, or Night for the cover styles (their base, and their fallback without a cover). */
export const scene = (s: IslandStyle): Scene => (s === 'cover' || s === 'blur' ? 'night' : s);

const HUES: Record<Scene, number[][]> = {
  night: [[109, 74, 255], [47, 107, 255], [20, 184, 166]], // violet, blue, teal
  aurora: [[16, 220, 130], [34, 211, 238], [168, 85, 247]], // green, teal, violet
  sunset: [[255, 120, 40], [244, 63, 145], [147, 51, 234]], // orange, pink, purple
  ocean: [[30, 90, 255], [6, 200, 230], [20, 120, 200]], // deep blue, cyan, sea blue
  mono: [[200, 204, 214], [170, 174, 186], [140, 144, 156]], // graphite light: only a sheen
};
/** Each scene's base: a dark gradient under the glows (luminance far below the glows'). */
export const BASES: Record<Scene, string> = {
  night: 'linear-gradient(165deg, rgb(22 24 52 / 0.95), rgb(9 10 24 / 0.96) 55%, rgb(4 5 10 / 0.97))',
  aurora: 'linear-gradient(165deg, rgb(8 30 36 / 0.95), rgb(6 14 22 / 0.96) 55%, rgb(3 6 10 / 0.97))',
  sunset: 'linear-gradient(165deg, rgb(44 16 38 / 0.95), rgb(20 9 24 / 0.96) 55%, rgb(8 4 10 / 0.97))',
  ocean: 'linear-gradient(165deg, rgb(6 26 52 / 0.95), rgb(4 12 28 / 0.96) 55%, rgb(2 5 12 / 0.97))',
  mono: 'linear-gradient(165deg, rgb(48 50 56 / 0.94), rgb(28 29 33 / 0.95) 55%, rgb(14 14 16 / 0.96))',
};
/** A scene's three glow colours at an intensity. */
export const hues = (s: Scene, level: GlowLevel = 'normal') => HUES[s].map((c) => dim(c, GLOW_LEVELS[level]));

export const NIGHT = hues('night');

export function glows(px: ArrayLike<number>, ceiling: number = GLOW_MAX, fallback: string[] = NIGHT): string[] {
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
  if (!picked.length) return fallback;
  return [...picked.map((c) => dim(c, ceiling)), ...fallback].slice(0, 3); // a single-colour cover keeps some night around it
}
