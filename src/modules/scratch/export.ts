// Scratchpad exports (SP-4), loaded on first use. Rust shows the save dialog and writes the file, so the webview never
// names a path; HTML is rendered here by markdown.ts and passed through DOMPurify before it leaves the page.
import { invoke } from '@tauri-apps/api/core';
import DOMPurify from 'dompurify';
import { htmlDocument, render, type MathMode } from './markdown';

const body = (md: string, math: MathMode = 'mathml') => DOMPurify.sanitize(render(md, math));

/** HTML (formulas as TeX source: Word, Outlook and Docs don't read MathML) plus the Markdown as plain text. */
export const copyRich = (md: string) => invoke('scratch_copy_rich', { html: body(md, 'tex'), text: md });

/** Each returns the saved path, or null when the dialog was cancelled. */
export const saveMarkdown = (title: string, md: string) => invoke<string | null>('scratch_export_md', { title, text: md });
export const saveHtml = (title: string, md: string) => invoke<string | null>('scratch_export_html', { title, html: htmlDocument(title, body(md)) });

/** PDF: the print dialog ("Microsoft Print to PDF") on the same document as the HTML export, in a hidden frame.
 *  The frame is sandboxed without scripts; allow-modals lets it print, allow-same-origin lets us call print(). */
export function print(title: string, md: string) {
  document.querySelector('iframe.tb-print')?.remove();
  const f = document.createElement('iframe');
  f.className = 'tb-print';
  f.setAttribute('sandbox', 'allow-same-origin allow-modals');
  f.setAttribute('aria-hidden', 'true');
  f.style.cssText = 'position:fixed;right:0;bottom:0;width:0;height:0;border:0';
  f.onload = () => {
    const w = f.contentWindow;
    if (!w) return;
    w.addEventListener('afterprint', () => setTimeout(() => f.remove(), 0), { once: true });
    w.focus();
    w.print();
  };
  f.srcdoc = htmlDocument(title, body(md), 'http://tbimg.localhost');
  document.body.append(f);
}
