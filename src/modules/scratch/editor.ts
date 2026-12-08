// Scratchpad live-preview Markdown editor (SP-3), loaded lazily by the Scratchpad page.
// CodeMirror 6 edits the Markdown text itself (lossless: what is stored is exactly what was typed); decorations
// render it in place and show the syntax again where the caret is, like Obsidian. Nothing from the note is ever
// parsed as HTML: widgets build their DOM themselves, or from our own renderer (markdown.ts) through DOMPurify.
import { EditorSelection, EditorState, Facet, StateEffect, StateField, type Extension, type Range } from '@codemirror/state';
import { Decoration, EditorView, ViewPlugin, WidgetType, keymap, placeholder, type DecorationSet, type ViewUpdate } from '@codemirror/view';
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
import { Language, LanguageSupport, syntaxTree } from '@codemirror/language';
import { markdownKeymap, markdownLanguage } from '@codemirror/lang-markdown';
import type { MarkdownConfig, MarkdownParser } from '@lezer/markdown';
import { invoke } from '@tauri-apps/api/core';
import DOMPurify from 'dompurify';
import TurndownService from 'turndown';
import { pending, release, reserve, spanOf } from './pending';
import { closeDollar, closesBlockMath, imageUrl, IMAGE_NAME, isBlockMathOpen, isWebUrl, needsRenderer, splitAlt } from './syntax';

const MAX_IMAGE = 20 * 1024 * 1024; // the Rust side checks too
const IMAGE_SRC = /^!\[([^\]\n]*)\]\(\s*([^\s)]+)\s*\)/;

const safe = (html: string) => DOMPurify.sanitize(html);

// The renderer (KaTeX, markdown-it: the `markdown` chunk) loads only for a note with math or a table, or once one is
// typed (SP-3). Until it is there a widget shows its source.
type Renderer = typeof import('./markdown');
let renderer: Renderer | undefined;
let loading: Promise<Renderer> | undefined;
const loadRenderer = () => (loading ??= import('./markdown').then((m) => (renderer = m)));

/** Loads the renderer first if this text needs it, so a note with math opens with its formulas drawn. */
export const preload = async (text: string) => void (needsRenderer(text) && (await loadRenderer()));

/** Fills a widget with rendered HTML, now or once the renderer has loaded. */
function fill(view: EditorView, el: HTMLElement, source: string, html: (r: Renderer) => string) {
  if (renderer) return void (el.innerHTML = safe(html(renderer)));
  el.textContent = source;
  loadRenderer().then(
    (r) => ((el.innerHTML = safe(html(r))), view.requestMeasure()),
    (e) => view.state.facet(report)(`Math and tables failed to load: ${e}`),
  );
}

// ---------- parsing: $inline$ and $$block$$ math (same rules as markdown.ts) ----------

const math: MarkdownConfig = {
  defineNodes: [{ name: 'BlockMath', block: true }, 'InlineMath', 'MathMark'],
  parseInline: [
    {
      name: 'InlineMath',
      parse(cx, next, pos) {
        if (next !== 36 || cx.char(pos + 1) === 36) return -1;
        // The block's whole text, not a slice: slicing per `$` would be quadratic on a line of prices.
        const close = closeDollar(cx.text, pos - cx.offset + 1, cx.end - cx.offset);
        if (close < 0) return -1;
        const end = close + cx.offset;
        return cx.addElement(cx.elt('InlineMath', pos, end + 1, [cx.elt('MathMark', pos, pos + 1), cx.elt('MathMark', end, end + 1)]));
      },
    },
  ],
  parseBlock: [
    {
      name: 'BlockMath',
      parse(cx, line) {
        const open = isBlockMathOpen(line.text.slice(line.pos));
        if (!open) return false;
        const from = cx.lineStart + line.pos;
        const marks = [cx.elt('MathMark', from, from + 2)];
        const close = () => {
          const e = cx.lineStart + line.text.trimEnd().length;
          marks.push(cx.elt('MathMark', e - 2, e));
          return e;
        };
        let to = open.oneLine ? close() : cx.lineStart + line.text.length;
        let closed = open.oneLine;
        // Unclosed: runs to the end of its container, like an unclosed code fence.
        // line.depth (containers this line continues) is untyped but is what lezer's own FencedCode checks.
        while (!closed && cx.nextLine() && (line as unknown as { depth: number }).depth >= cx.depth) {
          marks.push(...line.markers);
          closed = closesBlockMath(line.text.slice(line.pos));
          to = closed ? close() : cx.lineStart + line.text.length;
        }
        if (closed) cx.nextLine(); // past the closing line
        cx.addElement(cx.elt('BlockMath', from, to, marks));
        return true;
      },
      endLeaf: (_cx, line) => isBlockMathOpen(line.text.slice(line.pos)) !== null,
    },
  ],
};

// GFM + math; markdownLanguage's data facet, so its Enter/Backspace list commands still apply.
const language = new Language(markdownLanguage.data, (markdownLanguage.parser as MarkdownParser).configure([math]), [], 'markdown');

// ---------- where the caret is ----------

const setFocus = StateEffect.define<boolean>();
const focused = StateField.define<boolean>({
  create: () => false,
  update: (v, tr) => tr.effects.reduce((a, e) => (e.is(setFocus) ? e.value : a), v),
});

/** Does a selection touch [from, to]? `inside`: only a caret strictly inside or a selection overlapping it counts. */
function touches(s: EditorState, from: number, to: number, inside = false) {
  return s.field(focused) && s.selection.ranges.some((r) => (inside ? r.from < to && r.to > from : r.from <= to && r.to >= from));
}
const linesTouch = (s: EditorState, from: number, to: number) => touches(s, s.doc.lineAt(from).from, s.doc.lineAt(to).to);

/** Errors (image too big, link refused) go to the page's error line. */
const report = Facet.define<(msg: string) => void, (msg: string) => void>({ combine: (v) => v[0] ?? (() => {}) });

function openLink(view: EditorView, href: string) {
  if (isWebUrl(href)) invoke('open_url', { url: href }).catch((e) => view.state.facet(report)(String(e)));
  else view.state.facet(report)('Only http and https links open');
}

/** Clicks on rendered links: never navigate the webview; Ctrl+click opens in the browser. */
function linkClick(view: EditorView, e: MouseEvent): boolean {
  const el = (e.target as Element | null)?.closest?.('[data-href], a[href]');
  if (!el) return false;
  e.preventDefault();
  if (e.type === 'mousedown' && (e.ctrlKey || e.metaKey)) {
    openLink(view, el.getAttribute('data-href') ?? el.getAttribute('href') ?? '');
    return true;
  }
  return e.type === 'click';
}

// ---------- widgets ----------

class MathWidget extends WidgetType {
  constructor(readonly tex: string, readonly display: boolean, readonly preview = false) {
    super();
  }
  eq(o: MathWidget) {
    return o.tex === this.tex && o.display === this.display && o.preview === this.preview;
  }
  toDOM(view: EditorView) {
    const el = document.createElement(this.display ? 'div' : 'span');
    el.className = this.display ? 'cm-tb-math cm-tb-math-block' : 'cm-tb-math';
    fill(view, el, this.tex, (r) => r.renderMath(this.tex.trim() || '\\square', this.display));
    if (!this.preview) {
      el.title = 'Click to edit';
      // Click: put the caret inside the formula, which shows its source.
      el.addEventListener('mousedown', (e) => {
        e.preventDefault();
        const pos = view.posAtDOM(el);
        const off = this.display ? view.state.sliceDoc(pos, pos + 200).indexOf('$$') + 2 : 1;
        view.focus();
        view.dispatch({ selection: { anchor: pos + Math.max(off, 1) } });
      });
    }
    return el;
  }
  ignoreEvent() {
    return true;
  }
}

class ImageWidget extends WidgetType {
  constructor(readonly name: string, readonly alt: string, readonly width: number | undefined, readonly preview = false) {
    super();
  }
  eq(o: ImageWidget) {
    return o.name === this.name && o.alt === this.alt && o.width === this.width && o.preview === this.preview;
  }
  toDOM(view: EditorView) {
    const wrap = document.createElement('span');
    wrap.className = 'cm-tb-img';
    const img = wrap.appendChild(document.createElement('img'));
    img.src = imageUrl(this.name)!;
    img.alt = this.alt;
    img.draggable = false;
    if (this.width) img.style.width = `${this.width}px`;
    if (this.preview) return wrap;
    // Dragging the wrapper moves the image's Markdown (CodeMirror handles draggable widgets).
    wrap.draggable = true;
    wrap.title = 'Drag to move · drag the corner to resize';
    const grip = wrap.appendChild(document.createElement('span'));
    grip.className = 'cm-tb-grip';
    grip.addEventListener('pointerdown', (e) => {
      e.preventDefault();
      e.stopPropagation();
      grip.setPointerCapture(e.pointerId);
      const x0 = e.clientX;
      const w0 = img.getBoundingClientRect().width;
      const max = view.contentDOM.clientWidth - 16;
      let w = Math.round(w0);
      const move = (ev: PointerEvent) => {
        w = Math.round(Math.min(max, Math.max(24, w0 + ev.clientX - x0)));
        img.style.width = `${w}px`;
      };
      const up = () => {
        grip.removeEventListener('pointermove', move);
        grip.removeEventListener('pointerup', up);
        grip.removeEventListener('pointercancel', up);
        setWidth(view, view.posAtDOM(wrap), w);
      };
      grip.addEventListener('pointermove', move);
      grip.addEventListener('pointerup', up);
      grip.addEventListener('pointercancel', up);
    });
    return wrap;
  }
  ignoreEvent(e: Event) {
    return e.type !== 'dragstart';
  }
}

function setWidth(view: EditorView, pos: number, w: number) {
  const m = IMAGE_SRC.exec(view.state.sliceDoc(pos, pos + 500));
  if (!m) return;
  const insert = `![${splitAlt(m[1]).alt}|${w}](${m[2]})`;
  view.dispatch({ changes: { from: pos, to: pos + m[0].length, insert }, userEvent: 'input.resize' });
}

class CheckWidget extends WidgetType {
  constructor(readonly checked: boolean) {
    super();
  }
  eq(o: CheckWidget) {
    return o.checked === this.checked;
  }
  toDOM(view: EditorView) {
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.className = 'cm-tb-check';
    box.checked = this.checked;
    box.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const pos = view.posAtDOM(box) + 1; // the char between [ ]
      view.dispatch({ changes: { from: pos, to: pos + 1, insert: this.checked ? ' ' : 'x' }, userEvent: 'input.check' });
    });
    box.addEventListener('click', (e) => e.preventDefault());
    return box;
  }
  ignoreEvent() {
    return true;
  }
}

class BulletWidget extends WidgetType {
  eq() {
    return true;
  }
  toDOM() {
    const s = document.createElement('span');
    s.className = 'cm-tb-bullet';
    s.textContent = '•';
    return s;
  }
}
const bullet = Decoration.replace({ widget: new BulletWidget() });

/** A rendered table (our renderer + DOMPurify). Click to edit its source; Ctrl+click a link opens it. */
class TableWidget extends WidgetType {
  constructor(readonly src: string) {
    super();
  }
  eq(o: TableWidget) {
    return o.src === this.src;
  }
  toDOM(view: EditorView) {
    const el = document.createElement('div');
    el.className = 'cm-tb-table';
    fill(view, el, this.src, (r) => r.render(this.src));
    el.addEventListener('click', (e) => linkClick(view, e));
    el.addEventListener('mousedown', (e) => {
      if (linkClick(view, e)) return;
      e.preventDefault();
      view.focus();
      view.dispatch({ selection: { anchor: view.posAtDOM(el) } });
    });
    return el;
  }
  ignoreEvent() {
    return true;
  }
}

// ---------- decorations ----------

const HIDE = Decoration.replace({});
const markCache = new Map<string, Decoration>();
const mark = (cls: string) => markCache.get(cls) ?? (markCache.set(cls, Decoration.mark({ class: cls })), markCache.get(cls)!);
const line = (cls: string) => Decoration.line({ class: cls });

function lines(s: EditorState, from: number, to: number, cls: string, out: Range<Decoration>[]) {
  for (let p = from; p <= to; ) {
    const l = s.doc.lineAt(p);
    out.push(line(cls).range(l.from));
    p = l.to + 1;
  }
}

const INLINE: Record<string, string> = { Emphasis: 'cm-tb-i', StrongEmphasis: 'cm-tb-b', Strikethrough: 'cm-tb-s', InlineCode: 'cm-tb-c' };
const INLINE_MARKS = new Set(['EmphasisMark', 'StrikethroughMark', 'CodeMark']);
const RAW = new Set(['HTMLTag', 'HTMLBlock', 'Comment', 'CommentBlock', 'ProcessingInstruction', 'ProcessingInstructionBlock']);

/** Inline styling for the visible part of the document (a view plugin: cheap on long notes). */
function inlineDecos(view: EditorView): DecorationSet {
  const s = view.state;
  const out: Range<Decoration>[] = [];
  const hide = (from: number, to: number) => from < to && out.push(HIDE.range(from, to));
  for (const vr of view.visibleRanges) {
    syntaxTree(s).iterate({
      from: vr.from,
      to: vr.to,
      enter(n) {
        const name = n.name;
        const node = n.node;
        if (name === 'BlockMath' || name === 'Table') return false; // the block field draws these
        const h = /^ATXHeading(\d)$/.exec(name);
        if (h) {
          out.push(line(`cm-tb-h cm-tb-h${h[1]}`).range(s.doc.lineAt(n.from).from));
          const m = node.firstChild;
          if (m?.name === 'HeaderMark' && !linesTouch(s, n.from, n.to)) hide(m.from, Math.min(m.to + 1, n.to));
          return;
        }
        if (INLINE[name]) {
          out.push(mark(INLINE[name]).range(n.from, n.to));
          if (!touches(s, n.from, n.to)) for (let c = node.firstChild; c; c = c.nextSibling) if (INLINE_MARKS.has(c.name)) hide(c.from, c.to);
          return;
        }
        switch (name) {
          case 'Link': {
            const marks = node.getChildren('LinkMark');
            const url = node.getChild('URL');
            const href = url ? s.sliceDoc(url.from, url.to) : '';
            if (marks.length >= 2) {
              out.push(Decoration.mark({ class: 'cm-tb-link', attributes: { 'data-href': href, title: `${href}\nCtrl+click to open` } }).range(marks[0].to, marks[1].from));
              if (!touches(s, n.from, n.to)) {
                hide(n.from, marks[0].to);
                hide(marks[1].from, n.to);
              }
            }
            return;
          }
          case 'URL': {
            const p = node.parent?.name;
            if (p !== 'Link' && p !== 'Image' && p !== 'LinkReference') {
              const href = s.sliceDoc(n.from, n.to);
              out.push(Decoration.mark({ class: 'cm-tb-link', attributes: { 'data-href': href, title: 'Ctrl+click to open' } }).range(n.from, n.to));
            }
            return;
          }
          case 'Image': {
            const m = IMAGE_SRC.exec(s.sliceDoc(n.from, n.to));
            if (!m || !IMAGE_NAME.test(m[2])) return false;
            const { alt, width } = splitAlt(m[1]);
            if (!touches(s, n.from, n.to, true)) out.push(Decoration.replace({ widget: new ImageWidget(m[2], alt, width) }).range(n.from, n.to));
            else {
              out.push(mark('cm-tb-src').range(n.from, n.to));
              out.push(Decoration.widget({ widget: new ImageWidget(m[2], alt, width, true), side: 1 }).range(n.to));
            }
            return false;
          }
          case 'InlineMath':
            if (!touches(s, n.from, n.to)) out.push(Decoration.replace({ widget: new MathWidget(s.sliceDoc(n.from + 1, n.to - 1), false) }).range(n.from, n.to));
            else out.push(mark('cm-tb-src').range(n.from, n.to));
            return false;
          case 'ListMark':
            if (node.parent?.parent?.name === 'BulletList' && !touches(s, n.from, n.to + 1)) {
              if (node.nextSibling?.name === 'Task') hide(n.from, Math.min(n.to + 1, node.nextSibling.from));
              else out.push(bullet.range(n.from, n.to));
            } else out.push(mark('cm-tb-muted').range(n.from, n.to));
            return;
          case 'TaskMarker':
            if (!touches(s, n.from, n.to)) out.push(Decoration.replace({ widget: new CheckWidget(/x/i.test(s.sliceDoc(n.from, n.to))) }).range(n.from, n.to));
            return;
          case 'Blockquote':
            lines(s, n.from, n.to, 'cm-tb-quote', out);
            return;
          case 'QuoteMark':
            if (!linesTouch(s, n.from, n.to)) hide(n.from, s.sliceDoc(n.to, n.to + 1) === ' ' ? n.to + 1 : n.to);
            return;
          case 'FencedCode':
          case 'CodeBlock':
            lines(s, n.from, n.to, 'cm-tb-code', out);
            for (let c = node.firstChild; c; c = c.nextSibling) if (c.name === 'CodeMark' || c.name === 'CodeInfo') out.push(mark('cm-tb-muted').range(c.from, c.to));
            return false;
          case 'HorizontalRule':
            if (!linesTouch(s, n.from, n.to)) {
              out.push(line('cm-tb-hr').range(s.doc.lineAt(n.from).from));
              hide(n.from, n.to);
            }
            return;
          case 'Escape':
            if (!touches(s, n.from, n.to)) hide(n.from, n.from + 1);
            return;
        }
        if (RAW.has(name)) {
          // Raw HTML is shown as source, never rendered.
          out.push(mark('cm-tb-raw').range(n.from, n.to));
          return false;
        }
      },
    });
  }
  return Decoration.set(out, true);
}

const inline = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = inlineDecos(view);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.viewportChanged || u.selectionSet || u.focusChanged || syntaxTree(u.state) !== syntaxTree(u.startState))
        this.decorations = inlineDecos(u.view);
    }
  },
  { decorations: (p) => p.decorations },
);

/** Block math and tables: whole-line widgets, which CodeMirror only takes from a state field. */
function blockDecos(s: EditorState): DecorationSet {
  const out: Range<Decoration>[] = [];
  syntaxTree(s).iterate({
    enter(n) {
      if (n.name === 'BlockMath') {
        const marks = n.node.getChildren('MathMark');
        const closed = marks.length > 1;
        const tex = s.sliceDoc(marks[0].to, closed ? marks[marks.length - 1].from : n.to);
        const from = s.doc.lineAt(n.from).from;
        const to = s.doc.lineAt(n.to).to;
        if (!linesTouch(s, n.from, n.to)) out.push(Decoration.replace({ widget: new MathWidget(tex, true), block: true }).range(from, to));
        else {
          lines(s, from, to, 'cm-tb-mathsrc', out);
          out.push(Decoration.widget({ widget: new MathWidget(tex, true, true), block: true, side: 1 }).range(to));
        }
        return false;
      }
      if (n.name === 'Table') {
        const from = s.doc.lineAt(n.from).from;
        const to = s.doc.lineAt(n.to).to;
        if (!linesTouch(s, n.from, n.to)) out.push(Decoration.replace({ widget: new TableWidget(s.sliceDoc(from, to)), block: true }).range(from, to));
        else lines(s, from, to, 'cm-tb-tablesrc', out);
        return false;
      }
      // Leaf blocks hold neither: skip their insides.
      if (/^(Paragraph|ATXHeading|SetextHeading|FencedCode|CodeBlock|HTMLBlock)/.test(n.name)) return false;
    },
  });
  return Decoration.set(out, true);
}

const blocks = StateField.define<DecorationSet>({
  create: blockDecos,
  update: (deco, tr) =>
    tr.docChanged || tr.selection || tr.effects.some((e) => e.is(setFocus)) || syntaxTree(tr.state) !== syntaxTree(tr.startState) ? blockDecos(tr.state) : deco,
  provide: (f) => EditorView.decorations.from(f),
});

// ---------- input: images, rich paste, links ----------

async function insertImages(view: EditorView, files: File[], at?: number) {
  if (!files.length) return;
  // The target, captured now and mapped through edits made while the files are read and saved (M8).
  const sel = view.state.selection.main;
  const r = reserve(at === undefined ? sel : { from: at, to: at });
  view.dispatch({ effects: r.effect });
  const names: string[] = [];
  for (const f of files) {
    if (f.size > MAX_IMAGE) {
      view.state.facet(report)(`${f.name || 'Image'}: too large (up to 20 MB)`);
      continue;
    }
    try {
      names.push(await invoke<string>('scratch_image_save', new Uint8Array(await f.arrayBuffer())));
    } catch (e) {
      view.state.facet(report)(`${f.name || 'Image'}: ${e}`);
    }
  }
  if (!view.dom.isConnected) return; // the editor closed meanwhile
  const span = spanOf(view.state, r.id);
  if (!span) {
    // Another note was opened, or the text was replaced from another surface.
    if (names.length) view.state.facet(report)('Image not inserted: the note changed while it was saved');
    return;
  }
  if (!names.length) return view.dispatch({ effects: release(r.id) });
  const insert = names.map((n) => `![](${n})`).join('\n');
  view.dispatch({
    changes: { ...span, insert },
    selection: { anchor: span.from + insert.length },
    effects: release(r.id),
    userEvent: 'input.paste',
    scrollIntoView: true,
  });
  view.focus();
}

const images = (files: Iterable<File> | undefined) => [...(files ?? [])].filter((f) => f.type.startsWith('image/'));

// HTML from other apps becomes Markdown; formatting-free HTML (code editors, plain pages) is pasted as plain text.
const RICH = 'a[href],b,strong,i,em,h1,h2,h3,h4,h5,h6,ul,ol,table,blockquote,pre,s,del';
let turndown: TurndownService | undefined;
function htmlToMarkdown(html: string): string | null {
  const doc = new DOMParser().parseFromString(html, 'text/html'); // inert: no scripts run, no images load
  if (!doc.body.querySelector(RICH)) return null;
  if (!turndown) {
    turndown = new TurndownService({ headingStyle: 'atx', codeBlockStyle: 'fenced', bulletListMarker: '-', emDelimiter: '*', hr: '---' });
    turndown.remove(['script', 'style', 'title', 'noscript', 'iframe', 'object', 'embed', 'template', 'form', 'button', 'select', 'textarea']);
    // Google Docs wraps the whole selection in <b style="font-weight:normal">.
    turndown.addRule('gdocs', { filter: (n) => n.nodeName === 'B' && n.id.startsWith('docs-internal-guid'), replacement: (c) => c });
    // Only web links and web images survive (no javascript:, data:, file: …); images from the web stay links.
    turndown.addRule('links', {
      filter: (n) => n.nodeName === 'A' && !isWebUrl(n.getAttribute('href') ?? ''),
      replacement: (c) => c,
    });
    turndown.addRule('images', {
      filter: 'img',
      replacement: (_c, n) => {
        const src = (n as HTMLElement).getAttribute('src') ?? '';
        const alt = ((n as HTMLElement).getAttribute('alt') ?? '').replace(/[[\]\n]/g, ' ');
        return isWebUrl(src) ? `[${alt || 'image'}](${src})` : '';
      },
    });
  }
  return turndown.turndown(doc.body);
}

const handlers = EditorView.domEventHandlers({
  paste(e, view) {
    const dt = e.clipboardData;
    if (!dt) return false;
    const html = dt.getData('text/html');
    const md = html ? htmlToMarkdown(html) : null;
    if (md !== null) {
      view.dispatch(view.state.replaceSelection(md), { userEvent: 'input.paste', scrollIntoView: true });
      return true;
    }
    const imgs = images(dt.files);
    if (imgs.length) {
      insertImages(view, imgs);
      return true;
    }
    return false; // plain text: CodeMirror's own paste
  },
  drop(e, view) {
    const files = [...(e.dataTransfer?.files ?? [])];
    if (!files.length) return false; // moving text or an image inside the note: CodeMirror's own drop
    e.preventDefault();
    const imgs = images(files);
    if (imgs.length < files.length) view.state.facet(report)('Only images (PNG, JPEG, GIF, WebP) can be dropped here');
    insertImages(view, imgs, view.posAtCoords({ x: e.clientX, y: e.clientY }) ?? view.state.doc.length);
    return true;
  },
  mousedown: (e, view) => linkClick(view, e) && (e.ctrlKey || e.metaKey),
  click: (e, view) => linkClick(view, e),
});

/** Ctrl+B / Ctrl+I wrap the selection. */
const wrapWith = (m: string) => (view: EditorView) => {
  view.dispatch(
    view.state.changeByRange((r) => ({
      changes: [
        { from: r.from, insert: m },
        { from: r.to, insert: m },
      ],
      range: r.empty ? EditorSelection.cursor(r.from + m.length) : EditorSelection.range(r.from + m.length, r.to + m.length),
    })),
  );
  return true;
};

const theme = EditorView.theme({
  '&': { height: '100%', color: 'var(--text)', fontSize: '14px' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: "'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif", lineHeight: '1.6', overflow: 'auto' },
  '.cm-content': { padding: '6px 0 40vh', caretColor: 'var(--text)', maxWidth: '860px' },
  '.cm-line': { padding: '0 2px' },
  '.cm-cursor': { borderLeftColor: 'var(--text)' },
  '.cm-placeholder': { color: 'var(--muted)' },
  '.cm-tb-h': { fontWeight: '600', lineHeight: '1.35' },
  '.cm-tb-h1': { fontSize: '1.6em', paddingTop: '0.4em' },
  '.cm-tb-h2': { fontSize: '1.35em', paddingTop: '0.3em' },
  '.cm-tb-h3': { fontSize: '1.15em' },
  '.cm-tb-b': { fontWeight: '650' },
  '.cm-tb-i': { fontStyle: 'italic' },
  '.cm-tb-s': { textDecoration: 'line-through' },
  '.cm-tb-c, .cm-tb-code, .cm-tb-raw, .cm-tb-src, .cm-tb-mathsrc, .cm-tb-tablesrc': { fontFamily: "'Cascadia Mono', Consolas, monospace", fontSize: '0.9em' },
  '.cm-tb-c': { background: 'var(--card-sel)', borderRadius: '4px', padding: '1px 3px' },
  '.cm-tb-code': { background: 'var(--card)' },
  '.cm-tb-muted, .cm-tb-raw, .cm-tb-src, .cm-tb-mathsrc': { color: 'var(--muted)' },
  '.cm-tb-link': { color: 'var(--focus)', textDecoration: 'underline', textDecorationColor: 'color-mix(in srgb, var(--focus) 40%, transparent)', cursor: 'pointer' },
  '.cm-tb-quote': { borderLeft: '3px solid var(--border)', paddingLeft: '12px', color: 'var(--muted)' },
  '.cm-tb-hr': { borderBottom: '1px solid var(--border)', marginBottom: '0.7em' },
  '.cm-tb-bullet': { color: 'var(--muted)', display: 'inline-block', width: '0.8em' },
  '.cm-tb-check': { margin: '0 6px 0 0', verticalAlign: 'middle', cursor: 'pointer' },
  '.cm-tb-math': { cursor: 'text' },
  '.cm-tb-math-block': { textAlign: 'center', padding: '4px 0', overflowX: 'auto' },
  '.cm-tb-img': { display: 'inline-block', position: 'relative', maxWidth: '100%', verticalAlign: 'bottom', lineHeight: '0', cursor: 'grab' },
  '.cm-tb-img img': { maxWidth: '100%', height: 'auto', borderRadius: '4px' },
  '.cm-tb-grip': {
    position: 'absolute', right: '-3px', bottom: '-3px', width: '12px', height: '12px', borderRadius: '3px',
    background: 'var(--focus)', border: '2px solid var(--bg)', cursor: 'nwse-resize', opacity: '0', transition: 'opacity var(--fast)',
  },
  '.cm-tb-img:hover .cm-tb-grip': { opacity: '1' },
  '.cm-tb-table': { cursor: 'text', overflowX: 'auto', padding: '2px 0' },
  '.cm-tb-table table': { borderCollapse: 'collapse' },
  '.cm-tb-table th, .cm-tb-table td': { border: '1px solid var(--border)', padding: '3px 10px' },
  '.cm-tb-table a': { color: 'var(--focus)' },
});

// ---------- the editor ----------

export interface Editor {
  view: EditorView;
  /** Replace the text (an edit from another surface): no undo step, no change callback. */
  set(text: string): void;
  insertImages(files: File[]): void;
  destroy(): void;
}

export function createEditor(
  parent: HTMLElement,
  doc: string,
  on: { change(text: string): void; blur(): void; error(msg: string): void; label: string },
): Editor {
  let quiet = false;
  const extensions: Extension[] = [
    history(),
    keymap.of([{ key: 'Mod-b', run: wrapWith('**') }, { key: 'Mod-i', run: wrapWith('*') }, ...markdownKeymap, ...defaultKeymap, ...historyKeymap]),
    new LanguageSupport(language),
    EditorView.lineWrapping,
    placeholder('Notes, snippets, anything… Markdown, $math$, paste or drop images'),
    EditorView.contentAttributes.of({ spellcheck: 'false', 'aria-label': on.label }),
    focused,
    EditorView.focusChangeEffect.of((_s, f) => setFocus.of(f)),
    blocks,
    inline,
    pending,
    handlers,
    theme,
    report.of(on.error),
    EditorView.updateListener.of((u) => {
      if (u.docChanged && !quiet) on.change(u.state.doc.toString());
      if (u.focusChanged && !u.view.hasFocus) on.blur();
    }),
  ];
  const view = new EditorView({ parent, state: EditorState.create({ doc, extensions }) });
  return {
    view,
    set(text) {
      if (text === view.state.doc.toString()) return;
      quiet = true;
      view.setState(EditorState.create({ doc: text, extensions }));
      quiet = false;
    },
    insertImages: (files) => insertImages(view, images(files)),
    destroy: () => view.destroy(),
  };
}
