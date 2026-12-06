import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export interface NowPlaying {
  title: string;
  artist: string;
  album: string;
  app: string;
  playing: boolean;
  can_prev: boolean;
  can_next: boolean;
  can_play_pause: boolean;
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

export type Control = 'media_play_pause' | 'media_next' | 'media_prev';

/** Calls `cb` with the current session (null = nothing playing) now and on every change. Returns a stop function. */
export function track(cb: (np: NowPlaying | null) => void): () => void {
  // Only the latest answer may land: an older, slower snapshot never overwrites a newer one.
  let seq = 0;
  const set = (np: NowPlaying | null) => (seq++, cb(np));
  const load = async () => {
    const n = ++seq;
    const r = await invoke<NowPlaying | null>('media_state');
    if (n === seq) cb(r);
  };
  const uns = [listen<NowPlaying | null>('media-changed', (e) => set(e.payload)), listen('flyout-shown', load)];
  // Snapshot only once the listeners are in place, so no change can fall in between.
  Promise.allSettled(uns).then(load);
  return () => uns.forEach((u) => u.then((f) => f()));
}
