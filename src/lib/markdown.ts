// Release notes (About page) are remote, untrusted Markdown shown in a WebView that can call the app over IPC, so only
// plain formatting survives: raw HTML is never rendered, the only attributes are href/title, links must be https, and
// images are not loaded (their alt text stays). Links never navigate the WebView: the page opens them via `open_url`.
import DOMPurify from 'dompurify';
import MarkdownIt from 'markdown-it';

const TAGS = ['p', 'br', 'hr', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'ul', 'ol', 'li', 'strong', 'em', 'b', 'i', 'del', 's', 'code', 'pre',
  'blockquote', 'a', 'table', 'thead', 'tbody', 'tr', 'th', 'td'];

const md = new MarkdownIt({ html: false });
md.renderer.rules.image = (tokens, idx, opts, env, self) => md.utils.escapeHtml(self.renderInlineAsText(tokens[idx].children ?? [], opts, env));

export function renderMarkdown(src: string): string {
  if (!DOMPurify.isSupported) return ''; // never hand back unsanitized HTML
  return DOMPurify.sanitize(md.render(src), { ALLOWED_TAGS: TAGS, ALLOWED_ATTR: ['href', 'title'], ALLOWED_URI_REGEXP: /^https:\/\//i, ALLOW_DATA_ATTR: false });
}
