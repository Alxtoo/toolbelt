import type { GlowLevel, IslandStyle } from './island';
import type { OverviewItem } from './layout';

export interface Settings {
  hotkey: string;
  ocr_hotkey: string;
  color_hotkey: string;
  /** The recent copies at the mouse (CB-8). */
  quick_hotkey: string;
  history_limit: number;
  /** Find text in copied images (CB-10). */
  clipboard_ocr: boolean;
  modules: Record<string, boolean>;
  start_with_windows: boolean;
  check_updates: boolean;
  theme: 'subtle' | 'bold';
  /** Color mode; "system" follows Windows' app mode. */
  mode: 'system' | 'light' | 'dark';
  /** Overview cards in order (src/lib/layout.ts). */
  overview: OverviewItem[];
  /** Flyout header buttons (HEADER_BUTTONS) -> shown; see `headerButton` for a missing entry. */
  flyout_buttons: Record<string, boolean>;
  /** Flyout header icon size in px. */
  flyout_icon_size: 16 | 20 | 24;
  /** The "Now playing" card in the flyout. */
  flyout_media: boolean;
  /** The flyout island's background (lib/island.ts ISLAND_STYLES), its stars, glow drift and glow intensity. */
  island_style: IslandStyle;
  island_stars: boolean;
  island_motion: boolean;
  island_glow: GlowLevel;
  /** The window has a Windows backdrop to show through (output only). */
  glass?: boolean;
  /** The color mode in effect, "system" resolved (output only). */
  light?: boolean;
  /** config.toml couldn't be used at startup: why, and where it was kept (output only). */
  config_problem?: string | null;
  /** Config field -> why that hotkey isn't registered (output only). */
  hotkey_errors?: Record<string, string>;
}

/** The flyout's options (FL-2): saved by Settings, or by the flyout's Edit sheet through `flyout_layout_save`. */
export type FlyoutField = 'flyout_buttons' | 'flyout_icon_size' | 'flyout_media' | 'island_style' | 'island_stars' | 'island_motion' | 'island_glow';

/** Applies the look to this window: `data-theme` + `data-mode` pick the token set, `data-glass` the translucent page. */
export function applyLook(s: Settings) {
  const r = document.documentElement;
  r.dataset.theme = s.theme;
  r.dataset.mode = s.light ? 'light' : 'dark';
  r.toggleAttribute('data-glass', !!s.glass);
}

export const enabled = (s: Settings | null, id: string) => s?.modules[id] ?? true;

/** Flyout header buttons (FL-2): id, label, and the module that must be on for it (null: always available). */
export const HEADER_BUTTONS = [
  ['ocr', 'Copy text from screen', 'ocr'],
  ['colors', 'Pick a color', 'colors'],
  ['awake', 'Keep awake', 'awake'],
  ['settings', 'Settings', null],
  ['edit', 'Edit flyout', null],
  ['open', 'Open Toolbelt', null],
] as const;
export const ICON_SIZES = [
  [16, 'Small'],
  [20, 'Medium'],
  [24, 'Large'],
] as const;
/** A header button is switched on: a missing entry is on, except Open Toolbelt (off by default since Edit took its place). */
export const headerButton = (s: Settings | null, id: string) => s?.flyout_buttons?.[id] ?? id !== 'open';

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
