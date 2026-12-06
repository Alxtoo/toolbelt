import { invoke } from '@tauri-apps/api/core';

export interface Timer {
  id: number;
  label: string;
  due_at: number;
  kind: 'timer' | 'alarm';
  created_at: number;
  state: 'active' | 'fired' | 'dismissed';
}

export const name = (t: Timer) => t.label || (t.kind === 'alarm' ? 'Alarm' : 'Timer');

/** Countdown: 4:05, 1:02:03. */
export function left(t: Timer, now: number): string {
  const s = Math.max(0, Math.ceil((t.due_at - now) / 1000));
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
