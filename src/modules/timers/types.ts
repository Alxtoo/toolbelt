import { invoke } from '@tauri-apps/api/core';

export interface Timer {
  id: number;
  label: string;
  due_at: number;
  kind: 'timer' | 'alarm';
  created_at: number;
  state: 'active' | 'paused' | 'fired' | 'dismissed';
  left_ms: number | null; // paused: time left
}

/** Preset durations in minutes (Timers page creator, flyout tile). */
export const PRESETS = [1, 5, 10, 15, 25, 45, 60];

/** Running or paused: shown with the active ones. */
export const pending = (t: Timer) => t.state === 'active' || t.state === 'paused';

/** Creates a timer of `min` minutes, or (ms / at) from the creator. Rejects with a readable message. */
export const create = (o: { ms?: number; at?: [number, number]; label?: string }) =>
  invoke('timer_create', { ms: o.ms ?? null, at: o.at ?? null, label: o.label ?? '' });

export const name = (t: Timer) => t.label || (t.kind === 'alarm' ? 'Alarm' : 'Timer');

/** Countdown: 4:05, 1:02:03. */
export function left(t: Timer, now: number): string {
  const ms = t.state === 'paused' ? (t.left_ms ?? 0) : t.due_at - now;
  const s = Math.max(0, Math.ceil(ms / 1000));
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor(s / 60) % 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${mm.padStart(2, '0')}:${ss}` : `${mm}:${ss}`;
}

export const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

export const list = () => invoke<Timer[]>('timer_list');

/** Calls `cb` every second while the window is visible (hidden windows don't tick). Returns a stop function. */
export function ticker(cb: () => void): () => void {
  let id: number | undefined;
  const sync = () => {
    clearInterval(id);
    id = undefined;
    if (document.visibilityState === 'visible') {
      cb();
      id = window.setInterval(cb, 1000);
    }
  };
  sync();
  document.addEventListener('visibilitychange', sync);
  return () => (clearInterval(id), document.removeEventListener('visibilitychange', sync));
}
