// Scratchpad Markdown syntax helpers shared by the editor (editor.ts) and the renderer (markdown.ts). No dependencies,
// so the editor chunk doesn't pull in KaTeX or markdown-it (SP-3: those load only for math, tables and exports).

/** Where the webview loads stored images from (Rust's `tbimg` scheme; WebView2 serves it as http://<scheme>.localhost). */
export const IMG_BASE = 'http://tbimg.localhost/';
export const IMAGE_NAME = /^[0-9a-f]{64}\.(png|jpe?g|gif|webp)$/;

export const imageUrl = (src: string) => (IMAGE_NAME.test(src) ? IMG_BASE + src : null);
export const isWebUrl = (url: string) => /^https?:\/\/[^\s/]/i.test(url.trim());

/** Obsidian's width syntax: `![alt|300](x.png)` -> { alt: 'alt', width: 300 }. */
export function splitAlt(raw: string): { alt: string; width?: number } {
  const m = /^(.*?)\|\s*(\d{1,4})\s*$/s.exec(raw);
  return m ? { alt: m[1], width: Number(m[2]) || undefined } : { alt: raw };
}

const space = (c: number) => c === 32 || c === 9 || c === 10 || c === 13;

// The last scan that found no closer: s[from..end) has none, and whether a `$` closes doesn't depend on which opener
// started the scan, so a later opener inside that range fails at once. A line of prices is one pass, not one per `$`.
let miss = { s: '', max: -1, from: 0, end: -1 };

/** Inline math `$…$` (pandoc rules): `s[from - 1]` is the opening `$`. Returns the closing `$`'s index, or -1.
 *  No space after the opener or before the closer, no digit right after the closer ($5 and $10 stay text), one line.
 *  Pass the whole text with `from`/`max` (not a slice) so repeated calls on one line stay linear. */
export function closeDollar(s: string, from: number, max = s.length): number {
  if (from >= max || space(s.charCodeAt(from)) || s.charCodeAt(from) === 36) return -1;
  if (s === miss.s && max === miss.max && from >= miss.from && from <= miss.end) return -1;
  for (let i = from; i < max; i++) {
    const c = s.charCodeAt(i);
    if (c === 92) i++; // backslash: skip the escaped char
    else if (c === 10) return ((miss = { s, max, from, end: i }), -1);
    else if (c === 36 && !space(s.charCodeAt(i - 1))) {
      const n = s.charCodeAt(i + 1);
      if (!(n >= 48 && n <= 57)) return i;
    }
  }
  return ((miss = { s, max, from, end: max }), -1);
}

/** A line (from its first non-space char) opening block math. One-line `$$x$$` closes itself. */
export function isBlockMathOpen(rest: string): { oneLine: boolean } | null {
  if (!rest.startsWith('$$')) return null;
  const after = rest.slice(2).trimEnd();
  return { oneLine: after.length >= 2 && after.endsWith('$$') };
}
export const closesBlockMath = (line: string) => line.trimEnd().endsWith('$$');

export const escapeHtml = (s: string) =>
  s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);

/** Whether rendering this text needs the `markdown` chunk (KaTeX, markdown-it): it has a `$` or a table delimiter row. */
export const needsRenderer = (text: string) => text.includes('$') || /^(?=[^\n]*\|)(?=[^\n]*-)[ \t|:-]+$/m.test(text);
