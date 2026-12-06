export interface Settings {
  hotkey: string;
  ocr_hotkey: string;
  color_hotkey: string;
  history_limit: number;
  modules: Record<string, boolean>;
  start_with_windows: boolean;
  check_updates: boolean;
  /** Config field -> why that hotkey isn't registered (output only). */
  hotkey_errors?: Record<string, string>;
}

export const enabled = (s: Settings | null, id: string) => s?.modules[id] ?? true;

export function relTime(ms: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 45) return 'just now';
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} h ago`;
  const d = Math.round(h / 24);
  if (d < 7) return `${d} d ago`;
  return new Date(ms).toLocaleDateString();
}
