// node --test scripts/ : the scratchpad's Markdown renderer (src/modules/scratch/markdown.ts): safety, images, math.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { closeDollar, IMG_BASE, render, splitAlt, htmlDocument } from '../src/modules/scratch/markdown.ts';

const H = '0123456789abcdef'.repeat(4);

test('raw HTML and bad links never become markup', () => {
  const out = render('<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\nhi <b onclick=x>b</b>');
  assert.ok(!/<script|<img|<b /i.test(out), out);
  assert.match(out, /&lt;script&gt;/);
  for (const bad of ['javascript:alert(1)', 'JaVaScRiPt:alert(1)', 'vbscript:x', 'data:text/html,<script>x</script>', 'file:///C:/x']) {
    const html = render(`[x](${bad}) ![y](${bad}) <${bad}>`);
    assert.ok(!/href=|src=/.test(html), `${bad}: ${html}`);
  }
  assert.match(render('[x](https://example.com)'), /<a href="https:\/\/example.com">x<\/a>/);
  assert.match(render('see https://example.com/a'), /<a href="https:\/\/example.com\/a">/, 'bare URLs link');
});

test('images: only stored names display, with Obsidian width', () => {
  assert.equal(render(`![shot|300](${H}.png)`).trim(), `<p><img src="${IMG_BASE}${H}.png" alt="shot" width="300"></p>`);
  assert.match(render(`![a "q"](${H}.webp)`), /alt="a &quot;q&quot;"/);
  assert.equal(render('![x](https://e.com/a.png)').trim(), '<p><a href="https://e.com/a.png">x</a></p>', 'no network images');
  assert.ok(!/<img/.test(render(`![x](../${H}.png) ![y](${H}.svg) ![z](data:image/png;base64,AAAA)`)));
  // Only literal names: the startup sweep keeps images by the literal hash, so an entity-encoded name must not display.
  assert.ok(!/<img/.test(render(`![x](&#48;${H.slice(1)}.png)`)), 'entity-encoded name');
  assert.deepEqual(splitAlt('a|b|120'), { alt: 'a|b', width: 120 });
  assert.deepEqual(splitAlt('no width'), { alt: 'no width' });
});

test('math', () => {
  assert.match(render('$x^2$'), /<math[^>]*>.*<msup>/s);
  assert.match(render('$$\n\\frac{a}{b}\n$$'), /<div class="math">.*display="block".*<mfrac>/s);
  assert.match(render('$$a+b$$'), /class="math"/, 'one-line block');
  assert.equal(render('$5 and $10').trim(), '<p>$5 and $10</p>', 'prices stay text');
  assert.equal(render('\\$x$').includes('<math'), false, 'escaped dollar');
  assert.match(render('$x$', 'tex'), /<code>\$x\$<\/code>/);
  assert.ok(!/href=/.test(render('$\\href{javascript:alert(1)}{x}$')), 'KaTeX trust is off');
  assert.equal(closeDollar('$a $', 1), -1, 'space before the closer');
  assert.equal(closeDollar('$ a$', 1), -1, 'space after the opener');
  assert.equal(closeDollar('$a\nb$', 1), -1, 'one line');
  assert.equal(closeDollar('$a\\$b$', 1), 5);
  assert.equal(closeDollar('x $a$ $b$', 3), 4, 'still finds closers after the miss cache was filled');
});

test('a long line of prices stays linear', () => {
  const t0 = performance.now();
  const line = '$5 '.repeat(7000); // ~20k chars
  assert.ok(!render(line).includes('<math'));
  const long = '$5 '.repeat(100_000); // quadratic would be ~10^10 steps
  for (let i = 0; i < long.length; i += 3) assert.equal(closeDollar(long, i + 1), -1);
  assert.match(render(`${long}\n$x$`).slice(-300), /<math/, 'math on the next line still renders');
  assert.ok(performance.now() - t0 < 3000, `${performance.now() - t0} ms`);
});

test('task lists, tables, line breaks', () => {
  const t = render('- [ ] todo\n- [x] done\n- plain');
  assert.match(t, /<li class="task"><input type="checkbox" disabled> todo<\/li>/);
  assert.match(t, /<input type="checkbox" disabled checked> done/);
  assert.match(t, /<li>plain<\/li>/);
  assert.match(render('| a | b |\n|---|---|\n| 1 | 2 |'), /<table>[\s\S]*<td>1<\/td>/);
  assert.match(render('eggs\nmilk'), /eggs<br>\nmilk/, 'plain-text notes keep their lines');
});

test('exported document', () => {
  const d = htmlDocument('<T>', '<p>x</p>');
  assert.match(d, /<title>&lt;T&gt;<\/title>/);
  assert.match(d, /Content-Security-Policy" content="default-src 'none'; img-src data:; style/, 'images only from data: URIs');
  assert.match(htmlDocument('T', '', 'http://tbimg.localhost'), /img-src http:\/\/tbimg\.localhost;/);
});
