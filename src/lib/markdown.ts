// Release notes (About page) are remote, untrusted Markdown shown in a WebView that can call the app over IPC, so only
// plain formatting survives: raw HTML is sanitized away, the only attributes are href/title, links must be https, and
// images are not loaded (their alt text stays). Links never navigate the WebView: the page opens them via `open_url`.
import DOMPurify from 'dompurify';
import { Marked, type Tokens } from 'marked';

const TAGS = ['p', 'br', 'hr', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'ul', 'ol', 'li', 'strong', 'em', 'b', 'i', 'del', 's', 'code', 'pre',
  'blockquote', 'a', 'table', 'thead', 'tbody', 'tr', 'th', 'td'];

const md = new Marked({ gfm: true, async: false, renderer: { image: ({ text }: Tokens.Image) => text } });

export function renderMarkdown(src: string): string {
  if (!DOMPurify.isSupported) return ''; // never hand back unsanitized HTML
  const html = md.parse(src) as string;
  return DOMPurify.sanitize(html, { ALLOWED_TAGS: TAGS, ALLOWED_ATTR: ['href', 'title'], ALLOWED_URI_REGEXP: /^https:\/\//i, ALLOW_DATA_ATTR: false });
}
