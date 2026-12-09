import type { OverviewItem } from './layout';

export interface Settings {
  hotkey: string;
  ocr_hotkey: string;
  color_hotkey: string;
  history_limit: number;
  modules: Record<string, boolean>;
  start_with_windows: boolean;
  check_updates: boolean;
  theme: 'subtle' | 'bold';
  /** Color mode; "system" follows Windows' app mode. */
  mode: 'system' | 'light' | 'dark';
  /** Overview cards in order (src/lib/layout.ts). */
  overview: OverviewItem[];
  /** Flyout header buttons (ocr, colors, awake, settings, open) -> shown; missing = shown. */
  flyout_buttons: Record<string, boolean>;
  /** Flyout header icon size in px. */
  flyout_icon_size: 16 | 20 | 24;
  /** The "Now playing" card in the flyout. */
  flyout_media: boolean;
  /** The window has a Windows backdrop to show through (output only). */
  glass?: boolean;
  /** The color mode in effect, "system" resolved (output only). */
  light?: boolean;
  /** config.toml couldn't be used at startup: why, and where it was kept (output only). */
  config_problem?: string | null;
  /** Config field -> why that hotkey isn't registered (output only). */
  hotkey_errors?: Record<string, string>;
}

/** Applies the look to this window: `data-theme` + `data-mode` pick the token set, `data-glass` the translucent page. */
export function applyLook(s: Settings) {
  const r = document.documentElement;
  r.dataset.theme = s.theme;
  r.dataset.mode = s.light ? 'light' : 'dark';
  r.toggleAttribute('data-glass', !!s.glass);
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
