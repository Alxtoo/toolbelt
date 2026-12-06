// Color math for the editor: #RRGGBB <-> rgb (0-255) <-> hsl (h 0-360, s/l 0-100). HSL is kept as floats so
// rgb -> hsl -> rgb is exact; the UI rounds only for display.

export interface Rgb {
  r: number;
  g: number;
  b: number;
}
export interface Hsl {
  h: number;
  s: number;
  l: number;
}

/** `#RRGGBB`, `RRGGBB` or `#RGB` (any case) -> rgb; null if it isn't one. */
export function hexToRgb(hex: string): Rgb | null {
  let h = hex.trim().replace(/^#/, '');
  if (/^[0-9a-f]{3}$/i.test(h)) h = [...h].map((c) => c + c).join('');
  if (!/^[0-9a-f]{6}$/i.test(h)) return null;
  const n = parseInt(h, 16);
  return { r: n >> 16, g: (n >> 8) & 255, b: n & 255 };
}

const byte = (v: number) => Math.max(0, Math.min(255, Math.round(v)));

/** -> `#RRGGBB` (uppercase, like the picker). */
export const rgbToHex = ({ r, g, b }: Rgb) => '#' + [r, g, b].map((v) => byte(v).toString(16).padStart(2, '0')).join('').toUpperCase();

export const cssRgb = ({ r, g, b }: Rgb) => `rgb(${byte(r)}, ${byte(g)}, ${byte(b)})`;

export function rgbToHsl({ r, g, b }: Rgb): Hsl {
  [r, g, b] = [r / 255, g / 255, b / 255];
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const d = max - min;
  if (d === 0) return { h: 0, s: 0, l: l * 100 };
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return { h: (h * 60 + 360) % 360, s: s * 100, l: l * 100 };
}

export function hslToRgb({ h, s, l }: Hsl): Rgb {
  const [S, L] = [s / 100, l / 100];
  const c = (1 - Math.abs(2 * L - 1)) * S;
  const hp = (((h % 360) + 360) % 360) / 60;
  const x = c * (1 - Math.abs((hp % 2) - 1));
  const [r, g, b] = hp < 1 ? [c, x, 0] : hp < 2 ? [x, c, 0] : hp < 3 ? [0, c, x] : hp < 4 ? [0, x, c] : hp < 5 ? [x, 0, c] : [c, 0, x];
  const m = L - c / 2;
  return { r: byte((r + m) * 255), g: byte((g + m) * 255), b: byte((b + m) * 255) };
}
