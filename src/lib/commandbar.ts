// The flyout's search bar (FL-3): what a text can start, in which order it shows, and which row is preselected. Pure:
// tested by scripts/commandbar.test.mjs; modules/clipboard/Card.svelte only draws and runs the rows.
import type { Clip } from '../modules/clipboard/types';
import type { Conversion } from '../modules/convert/convert';
import { clock, dayNames } from '../modules/timers/types.ts';
import type { IconName } from './icons';

/** `timer_preview`'s answer. */
export interface TimerPreview {
  kind: 'timer' | 'alarm';
  length: string | null; // timers: "25 min"
  at: number | null; // alarms: local minutes since midnight
  days: number;
  label: string;
}
/** `flyout_search`'s answer. */
export interface Found {
  snippets: { id: number; name: string; preview: string }[];
  notes: { id: number | null; title: string; excerpt: string }[]; // id null: the scratchpad
}

export interface Tool {
  id: string; // a page's is its view in the main window
  name: string;
  icon: IconName;
  module: string | null; // must be on; null: always there
  page: boolean;
  also: string[]; // other names, English and French
}
const page = (id: string, name: string, icon: IconName, also: string[], module: string | null = id): Tool => ({ id, name, icon, module, page: true, also });
// Pages have the names and icons of modules.ts (not imported here: it would load every page into the flyout).
export const TOOLS: Tool[] = [
  { id: 'awake', name: 'Keep awake', icon: 'coffee', module: 'awake', page: false, also: ['veille', 'caffeine', 'no sleep'] },
  { id: 'ocr', name: 'Copy text from screen', icon: 'scan-text', module: 'ocr', page: false, also: ['ocr', 'copier le texte'] },
  { id: 'pick', name: 'Pick a color', icon: 'pipette', module: 'colors', page: false, also: ['color picker', 'pipette', 'couleur'] },
  page('overview', 'Overview', 'overview', ['home', 'accueil'], null),
  page('clipboard', 'Clipboard', 'clipboard', ['history', 'historique', 'presse-papiers']),
  page('timers', 'Timers', 'clock', ['alarms', 'minuteur', 'alarmes']),
  page('mail', 'Codes', 'key-round', ['gmail']),
  page('media', 'Media', 'music', ['music', 'musique']),
  page('scratch', 'Scratchpad', 'notebook', ['notes', 'bloc-notes']),
  page('colors', 'Colors', 'palette', ['palette', 'couleurs']),
  page('convert', 'Convert', 'convert', ['units', 'convertir', 'unités']),
  page('settings', 'Settings', 'gear', ['preferences', 'réglages', 'paramètres'], null),
  page('about', 'About', 'info', ['version', 'updates', 'à propos', 'mises à jour'], null),
];

/** Snippets, notes and tools need this many characters. */
export const MIN_CHARS = 2;
const MAX_TOOLS = 3;

/** Lowercase, no accents, words separated by one space. */
const plain = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/[\s-]+/g, ' ').trim();

/** The tools whose name or alias has a word starting with the text; one named exactly so comes first (`exact`). */
export function matchTools(query: string, on: (module: string) => boolean): { tool: Tool; exact: boolean }[] {
  const q = plain(query);
  if (q.length < MIN_CHARS) return [];
  return TOOLS.filter((t) => t.module === null || on(t.module))
    .map((tool) => ({ tool, names: [tool.name, ...tool.also].map(plain) }))
    .filter(({ names }) => names.some((n) => ` ${n}`.includes(` ${q}`)))
    .map(({ tool, names }) => ({ tool, exact: names.includes(q) }))
    .sort((a, b) => Number(b.exact) - Number(a.exact))
    .slice(0, MAX_TOOLS);
}

/** "25 min · tea", "07:30 · Weekdays · wake up". */
export const timerText = (t: TimerPreview) =>
  [t.length, t.at !== null && clock(new Date(2000, 0, 1, 0, t.at).getTime()), dayNames(t.days), t.label].filter(Boolean).join(' · ');

/** One row of the list. `key` stays the same across reloads. */
export type Row = { key: string } & (
  | { kind: 'conv'; conv: Conversion }
  | { kind: 'timer'; timer: TimerPreview; input: string }
  | { kind: 'tool'; tool: Tool; exact: boolean }
  | { kind: 'snippet'; snippet: Found['snippets'][number] }
  | { kind: 'note'; note: Found['notes'][number] }
  | { kind: 'clip'; clip: Clip }
);

/** The rows under the box, top to bottom, without the conversion (known at once, the others when they are loaded). */
export function rowsFor(input: string, timer: TimerPreview | null, tools: ReturnType<typeof matchTools>, found: Found, clips: Clip[]): Row[] {
  return [
    ...(timer ? [{ key: 'timer', kind: 'timer', timer, input } as const] : []),
    ...tools.map((t) => ({ key: `tool:${t.tool.id}`, kind: 'tool', ...t }) as const),
    ...found.snippets.map((snippet) => ({ key: `snippet:${snippet.id}`, kind: 'snippet', snippet }) as const),
    ...found.notes.map((note) => ({ key: `note:${note.id ?? 'scratchpad'}`, kind: 'note', note }) as const),
    ...clips.map((clip) => ({ key: `clip:${clip.id}`, kind: 'clip', clip }) as const),
  ];
}

/** The row Enter runs until the user moves: a conversion, a timer or a tool named exactly, else the first clip, else the first. */
export function preselected(rows: Row[]): number {
  const wants = [(r: Row) => r.kind === 'conv', (r: Row) => r.kind === 'timer', (r: Row) => r.kind === 'tool' && r.exact, (r: Row) => r.kind === 'clip'];
  for (const w of wants) {
    const i = rows.findIndex(w);
    if (i >= 0) return i;
  }
  return 0;
}

/** The selected row: the one the user picked (by key) while it's there, else the preselected one. */
export function selected(rows: Row[], picked: string | null): number {
  const i = picked === null ? -1 : rows.findIndex((r) => r.key === picked);
  return i >= 0 ? i : preselected(rows);
}

const MAX_CLIPS = 100;
/** The rows to show: at most 100 clips, and the picked one wherever it is (a new copy pushes the others down). */
export function shown(rows: Row[], picked: string | null): Row[] {
  let clips = 0;
  return rows.filter((r) => r.kind !== 'clip' || ++clips <= MAX_CLIPS || r.key === picked);
}

/** The pick once an answer is shown. `first`, a new search's: none, so its preselected row. A reload of the same search:
 * the picked row, or what took its place if it's gone (a deleted clip). */
export function repick(before: Row[], after: Row[], picked: string | null, first: boolean): string | null {
  if (first) return null;
  if (picked === null || after.some((r) => r.key === picked)) return picked;
  const i = before.findIndex((r) => r.key === picked);
  return i < 0 ? null : (after[Math.min(i, after.length - 1)]?.key ?? null);
}

/** Enter in the search box. A command empties the box: a second press meant for it (within half a second) is dropped when
 * it is pressed, so it can't wait for the empty box's rows and paste the first clip. */
export function enterGuard(now: () => number = () => performance.now()) {
  let emptied = -Infinity;
  return {
    emptied: () => void (emptied = now()),
    /** This press (or double click) is one too many. */
    extra: (query: string) => !query && now() - emptied < 500,
  };
}

const FIELDS = 'input:not(.search), select, textarea, [contenteditable], .sheet';
const BUTTONS = 'button, a[href], summary';
/** The key belongs to the focused control, not to the list. A field other than the search box, or the edit sheet, owns
 * every key; a button or link only Enter and Space: it keeps the focus after a click, and the list's keys go on working. */
export function ownKey(target: EventTarget | null, key: string): boolean {
  const el = target as Partial<Element> | null; // the window and the document have no `closest`
  return !!el?.closest?.(FIELDS) || ((key === 'Enter' || key === ' ') && !!el?.closest?.(BUTTONS));
}

/** An arrow leaves the button that had the focus: the next Enter is the list's. */
export const leaveButton = (target: EventTarget | null) => (target as Partial<Element> | null)?.closest?.<HTMLElement>(BUTTONS)?.blur();

/** Runs one request at a time. While one runs only the newest of the others waits; those it replaces never answer. */
export function newest() {
  let busy = false;
  let next: (() => void) | null = null;
  return <T>(get: () => Promise<T>) =>
    new Promise<T>((ok, no) => {
      const run = () => {
        busy = true;
        get().then(ok, no).finally(() => {
          busy = false;
          const n = next;
          next = null;
          n?.();
        });
      };
      if (busy) next = run;
      else run();
    });
}
