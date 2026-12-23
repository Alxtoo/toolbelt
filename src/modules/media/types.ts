import { invoke } from '../../lib/ipc.ts';
import { listen } from '@tauri-apps/api/event';

export interface NowPlaying {
  id: string; // stable session id (source app id, + #2… for repeats)
  title: string;
  artist: string;
  album: string;
  app: string;
  playing: boolean;
  can_prev: boolean;
  can_next: boolean;
  can_play_pause: boolean;
  can_seek: boolean; // draggable timeline: never for browsers (MD-3)
  cover: string | null; // small PNG data URL
  timeline: Timeline | null; // null: the player reports no position
}

/** Milliseconds; updated_at is Unix ms (0 = unknown). */
export interface Timeline {
  position: number;
  duration: number;
  updated_at: number;
}

/** Share of the track played, 0 → 1, extrapolated from the player's last report while playing. */
export function progress(t: Timeline, playing: boolean, now: number): number {
  const pos = t.position + (playing && t.updated_at ? Math.max(0, now - t.updated_at) : 0);
  return t.duration > 0 ? Math.min(1, pos / t.duration) : 0;
}

/** Position in ms, extrapolated like `progress`. */
export const position = (t: Timeline, playing: boolean, now: number) => progress(t, playing, now) * t.duration;

/** 3:05, 1:02:03. */
export function fmt(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = String(Math.floor(s / 60) % 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${m.padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

export const seek = (id: string, position: number) => invoke('media_seek', { id, position: Math.round(position) });

export type Control = 'media_play_pause' | 'media_next' | 'media_prev';

/** Runs a control on one session (`id`), or on the current session when there is none. */
export function control(cmd: Control, id?: string) {
  return id ? invoke('media_control', { id, action: cmd.slice(6) }) : invoke(cmd);
}

/** Calls `cb` with the current session (null = nothing playing) now and on every change. Returns a stop function. */
export const track = (cb: (np: NowPlaying | null) => void) => follow('media_state', 'media-changed', cb);

/** Calls `cb` with every session (current first) now and on every change. Returns a stop function. */
export const trackAll = (cb: (all: NowPlaying[]) => void) => follow('media_sessions', 'media-sessions-changed', cb);

function follow<T>(cmd: string, event: string, cb: (v: T) => void): () => void {
  // Only the latest answer may land: an older, slower snapshot never overwrites a newer one.
  let seq = 0;
  const load = async () => {
    const n = ++seq;
    try {
      const r = await invoke<T>(cmd);
      if (n === seq) cb(r);
    } catch {
      // Refused while a player starts ("The device is not ready"): the last state stays until its next event.
    }
  };
  // Both events are payload-less (every window can listen): "changed, fetch what this window may read".
  const uns = [listen(event, load), listen('flyout-shown', load)];
  // Snapshot only once the listeners are in place, so no change can fall in between.
  Promise.allSettled(uns).then(load);
  return () => uns.forEach((u) => u.then((f) => f()));
}
