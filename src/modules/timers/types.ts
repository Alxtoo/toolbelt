import { invoke } from '@tauri-apps/api/core';

export interface Timer {
  id: number;
  label: string;
  due_at: number;
  kind: 'timer' | 'alarm';
  created_at: number;
  state: 'active' | 'paused' | 'fired' | 'dismissed';
  left_ms: number | null; // paused: time left
  remaining_ms?: number | null; // active duration: backend elapsed-time snapshot
  elapsed_due?: number; // renderer-local monotonic deadline
}

/** Preset durations in minutes (Timers page creator, flyout tile). */
export const PRESETS = [1, 5, 10, 15, 25, 45, 60];

/** Running or paused: shown with the active ones. */
export const pending = (t: Timer) => t.state === 'active' || t.state === 'paused';

/** Creates a timer of `min` minutes, or (ms / at) from the creator. Rejects with a readable message. */
export const create = (o: { ms?: number; at?: [number, number]; label?: string }) =>
  invoke('timer_create', { ms: o.ms ?? null, at: o.at ?? null, label: o.label ?? '' });

/** Worth the border beam: fired and not yet dismissed, or running in its last minute. */
export const urgent = (t: Timer, now: number) => t.state === 'fired' || (t.state === 'active' && remaining(t, now) <= 60_000);

const remaining = (t: Timer, now: number) => t.state === 'paused' ? (t.left_ms ?? 0)
  : t.kind === 'timer' && t.elapsed_due !== undefined ? t.elapsed_due - performance.now() : t.due_at - now;

export const name = (t: Timer) => t.label || (t.kind === 'alarm' ? 'Alarm' : 'Timer');

/** Countdown: 4:05, 1:02:03. */
export function left(t: Timer, now: number): string {
  const ms = remaining(t, now);
  const s = Math.max(0, Math.ceil(ms / 1000));
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor(s / 60) % 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${mm.padStart(2, '0')}:${ss}` : `${mm}:${ss}`;
}

export const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

export const list = async () => {
  const timers = await invoke<Timer[]>('timer_list');
  const elapsed = performance.now();
  return timers.map((t) => t.remaining_ms == null ? t : { ...t, elapsed_due: elapsed + t.remaining_ms });
};

/** Calls `cb` every `ms` (and at once on show) while the window is shown. Hidden windows don't tick: WebView2 still
 * reports them visible, so main.ts marks them `data-hidden` (from Rust) and fires `window-shown`. Returns a stop function. */
export function ticker(cb: () => void, ms = 1000): () => void {
  let id: number | undefined;
  const sync = () => {
    clearInterval(id);
    id = undefined;
    if (document.visibilityState === 'visible' && !document.documentElement.hasAttribute('data-hidden')) {
      cb();
      id = window.setInterval(cb, ms);
    }
  };
  sync();
  document.addEventListener('visibilitychange', sync);
  document.addEventListener('window-shown', sync);
  return () => (clearInterval(id), document.removeEventListener('visibilitychange', sync), document.removeEventListener('window-shown', sync));
}
