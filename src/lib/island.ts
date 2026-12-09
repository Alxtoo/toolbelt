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
