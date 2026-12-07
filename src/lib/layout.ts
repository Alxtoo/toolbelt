// The Overview layout (config `overview`): ordered cards, each full or half width, shown or hidden.
// Pure helpers, tested by scripts/layout.test.mjs.

export interface OverviewItem {
  id: string;
  width: 'full' | 'half';
  shown: boolean;
}

/** Overview pieces: their name in edit mode / Settings, and the modules they belong to (any enabled one shows it). */
export const PIECES: Record<string, { name: string; modules: string[] }> = {
  tools: { name: 'Quick actions', modules: ['awake', 'ocr', 'colors'] },
  media: { name: 'Now playing', modules: ['media'] },
  mail: { name: 'Latest code', modules: ['mail'] },
  timers: { name: 'Timers', modules: ['timers'] },
  scratch: { name: 'Scratchpad', modules: ['scratch'] },
  clipboard: { name: 'Recent clips', modules: ['clipboard'] },
};

/** Same as Rust's default (config.rs), for before the settings arrive. */
export const DEFAULT_LAYOUT: OverviewItem[] = [
  { id: 'tools', width: 'full', shown: true },
  { id: 'media', width: 'half', shown: true },
  { id: 'mail', width: 'half', shown: true },
  { id: 'timers', width: 'half', shown: true },
  { id: 'scratch', width: 'half', shown: false },
  { id: 'clipboard', width: 'full', shown: true },
];

/** The piece a module's "Show on Overview" switch controls, if any. */
export const pieceOf = (module: string) => Object.keys(PIECES).find((id) => PIECES[id].modules.includes(module));

/** Usable now: a known piece with at least one enabled module. */
export const available = (it: OverviewItem, on: (module: string) => boolean) => !!PIECES[it.id]?.modules.some(on);

/** A copy of `items` with the one at `from` moved to index `to`. */
export function move<T>(items: T[], from: number, to: number): T[] {
  const out = [...items];
  if (from === to || from < 0 || from >= out.length) return out;
  const [it] = out.splice(from, 1);
  out.splice(Math.max(0, Math.min(out.length, to)), 0, it);
  return out;
}

/** A copy of `items` with item `id` moved just before item `before` (null: to the end). Edit mode drags among the
 * visible cards only, so hidden ones keep their place relative to their neighbours. */
export function moveBefore<T extends { id: string }>(items: T[], id: string, before: string | null): T[] {
  const from = items.findIndex((it) => it.id === id);
  if (from < 0 || id === before) return [...items];
  const rest = items.filter((it) => it.id !== id);
  const to = before === null ? rest.length : rest.findIndex((it) => it.id === before);
  return move([...rest, items[from]], rest.length, to < 0 ? rest.length : to);
}

/** A copy of `items` with `id` changed by `patch`. */
export const patch = (items: OverviewItem[], id: string, p: Partial<OverviewItem>) => items.map((it) => (it.id === id ? { ...it, ...p } : it));

/** Index to drop at, from the pointer and the cards' boxes (reading order): before the first card whose middle is
 * after the pointer (same row: to its right; or a row below), else at the end. */
export function dropIndex(x: number, y: number, rects: { left: number; top: number; width: number; height: number }[]): number {
  const i = rects.findIndex((r) => y < r.top || (y < r.top + r.height && x < r.left + r.width / 2));
  return i < 0 ? rects.length : i;
}
