// Scratchpad Markdown -> HTML for exports and the editor's table widget (SP-4). Safe by construction: raw HTML in
// the Markdown is never parsed as HTML (html: false), links are only http(s)/mailto, images only our stored files.
// The editor (editor.ts) uses the same math rules (closeDollar, isBlockMathOpen) so both agree on what is a formula.
import MarkdownIt from 'markdown-it';
import katex from 'katex';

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

export function renderMath(tex: string, display: boolean): string {
  // MathML: Chromium/WebView2 draws it natively, so no KaTeX fonts or CSS ship. trust: false keeps \href & co. off.
  return katex.renderToString(tex, { displayMode: display, output: 'mathml', throwOnError: false, trust: false, strict: 'ignore', maxExpand: 500 });
}

export const escapeHtml = (s: string) =>
  s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);

/** `mathml`: formulas as MathML (in-app, HTML file, PDF). `tex`: their source in <code> (clipboard: Word/Docs don't read MathML). */
export type MathMode = 'mathml' | 'tex';

const md = new MarkdownIt({ html: false, linkify: true, breaks: true });
md.validateLink = (url) => isWebUrl(url) || /^mailto:[^\s]/i.test(url.trim()) || IMAGE_NAME.test(url.trim());

md.inline.ruler.after('escape', 'math_inline', (state, silent) => {
  if (state.src.charCodeAt(state.pos) !== 36 || state.src.charCodeAt(state.pos + 1) === 36) return false;
  const end = closeDollar(state.src, state.pos + 1, state.posMax);
  if (end < 0) return false;
  if (!silent) state.push('math_inline', 'math', 0).content = state.src.slice(state.pos + 1, end);
  state.pos = end + 1;
  return true;
});

md.block.ruler.before(
  'fence',
  'math_block',
  (state, start, end, silent) => {
    if (state.sCount[start] - state.blkIndent >= 4) return false;
    const lineText = (l: number) => state.src.slice(state.bMarks[l] + state.tShift[l], state.eMarks[l]);
    const open = isBlockMathOpen(lineText(start));
    if (!open) return false;
    if (silent) return true;
    const first = lineText(start).slice(2);
    let line = start;
    let tex: string;
    if (open.oneLine) tex = first.trimEnd().slice(0, -2);
    else {
      const parts = [first];
      // Unclosed: runs to the end of its container, like an unclosed code fence.
      while (++line < end && state.sCount[line] >= state.blkIndent) {
        const t = lineText(line);
        if (closesBlockMath(t)) {
          parts.push(t.trimEnd().slice(0, -2));
          break;
        }
        parts.push(t);
      }
      tex = parts.join('\n');
    }
    state.line = Math.min(line + 1, end);
    const tok = state.push('math_block', 'math', 0);
    tok.block = true;
    tok.content = tex;
    tok.map = [start, state.line];
    return true;
  },
  { alt: ['paragraph', 'reference', 'blockquote', 'list'] },
);

// Task lists: `- [ ] x` / `- [x] x`.
md.core.ruler.push('tasks', (state) => {
  const t = state.tokens;
  for (let i = 2; i < t.length; i++) {
    if (t[i].type !== 'inline' || t[i - 1].type !== 'paragraph_open' || t[i - 2].type !== 'list_item_open') continue;
    const first = t[i].children?.[0];
    const m = first?.type === 'text' ? /^\[([ xX])\](?:[ \t]|$)/.exec(first.content) : null;
    if (!first || !m) continue;
    first.content = first.content.slice(m[0].length);
    const box = new state.Token('task', 'input', 0);
    box.meta = { checked: m[1] !== ' ' };
    t[i].children!.unshift(box);
    t[i - 2].attrJoin('class', 'task');
  }
});

type Env = { math: MathMode; src: string };
const r = md.renderer.rules;
r.task = (t, i) => `<input type="checkbox" disabled${t[i].meta?.checked ? ' checked' : ''}> `;
r.math_inline = (t, i, _o, env) =>
  (env as Env | undefined)?.math === 'tex' ? `<code>$${escapeHtml(t[i].content)}$</code>` : renderMath(t[i].content, false);
r.math_block = (t, i, _o, env) =>
  (env as Env | undefined)?.math === 'tex'
    ? `<pre><code>$$\n${escapeHtml(t[i].content.trim())}\n$$</code></pre>\n`
    : `<div class="math">${renderMath(t[i].content, true)}</div>\n`;
r.image = (tokens, i, opts, env, self) => {
  const t = tokens[i];
  const src = String(t.attrGet('src') ?? '');
  const { alt, width } = splitAlt(self.renderInlineAsText(t.children ?? [], opts, env));
  // Only stored images display: no network loads, no base64 blobs. Web images become a link. The name must appear
  // literally in the note (not via entities or escapes), as the startup image sweep only looks for literal hashes.
  const url = (env as Env).src.includes(src) ? imageUrl(src) : null;
  if (!url) return `<a href="${escapeHtml(src)}">${escapeHtml(alt || src)}</a>`;
  return `<img src="${url}" alt="${escapeHtml(alt)}"${width ? ` width="${width}"` : ''}>`;
};

/** Markdown -> HTML fragment (the caller sanitizes with DOMPurify before it reaches a DOM). */
export const render = (src: string, math: MathMode = 'mathml'): string => md.render(src, { math, src } satisfies Env);

const DOC_CSS = `
body { font: 15px/1.6 'Segoe UI', system-ui, sans-serif; color: #1d1f23; max-width: 46em; margin: 2em auto; padding: 0 1.2em; }
h1, h2, h3, h4 { line-height: 1.25; margin: 1.2em 0 0.5em; }
code, pre { font-family: 'Cascadia Mono', Consolas, monospace; font-size: 0.9em; background: #f2f3f5; border-radius: 4px; }
code { padding: 0.1em 0.3em; }
pre { padding: 0.7em 1em; overflow-x: auto; white-space: pre-wrap; }
pre code { background: none; padding: 0; }
blockquote { margin: 0.8em 0; padding: 0 1em; border-left: 3px solid #d0d4da; color: #555b66; }
table { border-collapse: collapse; margin: 0.8em 0; }
th, td { border: 1px solid #d0d4da; padding: 0.3em 0.7em; }
img { max-width: 100%; height: auto; }
li.task { list-style: none; }
li.task > input { margin: 0 0.4em 0 -1.3em; }
.math { overflow-x: auto; margin: 0.8em 0; }
a { color: #1a5fd0; }
@media print { body { margin: 0; max-width: none; } a { color: inherit; } pre, blockquote, img, table { break-inside: avoid; } }
`;

/** A standalone document: its own CSP (no scripts, no network), readable offline. Images only from `img`: `data:` for the
 *  HTML file (Rust inlines them), the image scheme for printing in the app. */
export function htmlDocument(title: string, body: string, img: 'data:' | 'http://tbimg.localhost' = 'data:'): string {
  return `<!doctype html>
<html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${img}; style-src 'unsafe-inline'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<style>${DOC_CSS}</style>
</head><body>
${body}</body></html>
`;
}
