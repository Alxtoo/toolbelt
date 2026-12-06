// Regenerates every Toolbelt icon from the "card stack" geometry below: `node scripts/icons.mjs`.
// Outputs design/mark.svg (master), src-tauri/icons/* (app/installer), src-tauri/icons/tray/* and design/contact-sheet.png.
// Each small size has its own pixel grid so strokes land on whole pixels (crisp at 16/20/24/32 px).
import { Resvg } from '@resvg/resvg-js';
import { mkdirSync, writeFileSync } from 'node:fs';

const GREEN = '#3ccf8e';
const DOTS = { none: null, green: GREEN, amber: '#f2b33d', red: '#ef5a5a' };
const TILE = '#262a31'; // app icon background

// Boxes are outer pixel edges [x0, y0, x1, y1]; s = stroke width; rx = card corner radius (centerline).
const GRIDS = {
  12: { s: 1, rx: 1, line2: [3, 0, 9, 1], line1: [1, 2, 11, 3], card: [0, 4, 12, 11], bar: [2, 6, 4, 9] },
  16: { s: 1, rx: 1.5, line2: [4, 2, 12, 3], line1: [2, 4, 14, 5], card: [1, 6, 15, 14], bar: [3, 8, 5, 12] },
  20: { s: 2, rx: 2, line2: [5, 2, 15, 4], line1: [3, 5, 17, 7], card: [1, 8, 19, 18], bar: [4, 11, 6, 15] },
  24: { s: 2, rx: 2, line2: [6, 3, 18, 5], line1: [4, 7, 20, 9], card: [2, 11, 22, 21], bar: [5, 14, 7, 18] },
};

function glyph(grid, color) {
  const { s, rx, line2, line1, card, bar } = GRIDS[grid];
  const h = s / 2;
  // 1 px lines use butt caps over the full box: a round cap would leave grey half-pixels at the ends.
  const cap = s === 1 ? 0 : h;
  const line = ([x0, y0, x1]) => `M${x0 + cap} ${y0 + h}H${x1 - cap}`;
  const [cx0, cy0, cx1, cy1] = card;
  const [bx0, by0, bx1, by1] = bar;
  return (
    `<g fill="none" stroke="${color}" stroke-width="${s}" stroke-linecap="${s === 1 ? 'butt' : 'round'}">` +
    `<rect x="${cx0 + h}" y="${cy0 + h}" width="${cx1 - cx0 - s}" height="${cy1 - cy0 - s}" rx="${rx}"/>` +
    `<path d="${line(line1)}${line(line2)}"/></g>` +
    `<rect x="${bx0}" y="${by0}" width="${bx1 - bx0}" height="${by1 - by0}" rx="${s === 1 ? 0.5 : 1}" fill="${GREEN}"/>`
  );
}

const svg = (n, body) => `<svg xmlns="http://www.w3.org/2000/svg" width="${n}" height="${n}" viewBox="0 0 ${n} ${n}">${body}</svg>`;
const png = (src, width) => Buffer.from(new Resvg(src, { fitTo: width ? { mode: 'width', value: width } : undefined }).render().asPng());

// Tray: glyph only, full bleed; 32 px is the 16 px grid doubled.
function tray(n, color, dot) {
  const [grid, k] = n === 32 ? [16, 2] : [n, 1];
  const mark = `<g transform="scale(${k})">${glyph(grid, color)}</g>`;
  if (!dot) return svg(n, mark);
  // Status dot bottom-right with a transparent knock-out ring so it reads on any taskbar color.
  const f = n / 16, c = n - 3 * f;
  return svg(n,
    `<mask id="m"><rect width="${n}" height="${n}" fill="#fff"/><circle cx="${c}" cy="${c}" r="${4.5 * f}"/></mask>` +
    `<g mask="url(#m)">${mark}</g><circle cx="${c}" cy="${c}" r="${3 * f}" fill="${dot}"/>`);
}

// App icon: dark rounded tile + white mark. Small tiles use a pixel-aligned grid at a whole-pixel offset.
function app(n) {
  const small = { 16: [12, 1, 2, 3], 24: [16, 1, 4, 4], 32: [24, 1, 4, 4], 48: [16, 2, 8, 8], 64: [24, 2, 8, 8] }[n];
  const [grid, k, ox, oy] = small ?? [24, (n * 0.75) / 24, n / 8, n / 8];
  return svg(n,
    `<rect width="${n}" height="${n}" rx="${Math.max(3, n * 0.22)}" fill="${TILE}"/>` +
    `<g transform="translate(${ox} ${oy}) scale(${k})">${glyph(grid, '#fff')}</g>`);
}

function ico(images) {
  const head = Buffer.alloc(6 + 16 * images.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(images.length, 4);
  let offset = head.length;
  images.forEach(([n, data], i) => {
    const e = 6 + 16 * i;
    head[e] = n % 256; // 0 means 256
    head[e + 1] = n % 256;
    head.writeUInt16LE(1, e + 4);
    head.writeUInt16LE(32, e + 6);
    head.writeUInt32LE(data.length, e + 8);
    head.writeUInt32LE(offset, e + 12);
    offset += data.length;
  });
  return Buffer.concat([head, ...images.map(([, d]) => d)]);
}

const root = new URL('../', import.meta.url);
const out = (p, data) => writeFileSync(new URL(p, root), data);
mkdirSync(new URL('design/', root), { recursive: true });
mkdirSync(new URL('src-tauri/icons/tray/', root), { recursive: true });

out('design/mark.svg', svg(24, glyph(24, 'currentColor')).replace(/width="24" height="24" /, '') + '\n');

const SIZES = [16, 20, 24, 32];
const THEMES = { white: '#ffffff', black: '#000000' };
const trayPngs = {};
for (const [theme, color] of Object.entries(THEMES))
  for (const [status, dot] of Object.entries(DOTS))
    for (const n of SIZES) {
      const name = `${theme}-${status}-${n}`;
      trayPngs[name] = png(tray(n, color, dot));
      out(`src-tauri/icons/tray/${name}.png`, trayPngs[name]);
    }

const APP = [16, 24, 32, 48, 64, 128, 256, 512];
const appPngs = Object.fromEntries(APP.map((n) => [n, png(app(n))]));
out('src-tauri/icons/32x32.png', appPngs[32]);
out('src-tauri/icons/128x128.png', appPngs[128]);
out('src-tauri/icons/128x128@2x.png', appPngs[256]);
out('src-tauri/icons/icon.png', appPngs[512]);
out('src-tauri/icons/icon.ico', ico([16, 24, 32, 48, 64, 256].map((n) => [n, appPngs[n]])));

// Contact sheet: tray set + app icons on a dark and a light taskbar color, at 1x and 2x (nearest neighbour).
function sheet() {
  const uri = (b) => `data:image/png;base64,${b.toString('base64')}`;
  const img = (b, x, y, n, k) =>
    `<image href="${uri(b)}" x="${x}" y="${y}" width="${n * k}" height="${n * k}" image-rendering="${k > 1 ? 'optimizeSpeed' : 'optimizeQuality'}"/>`;
  const text = (s, x, y, fill) => `<text x="${x}" y="${y}" font-family="Segoe UI, sans-serif" font-size="11" fill="${fill}">${s}</text>`;
  const W = 900, panelH = 640;
  let body = '';
  [['#1f1f1f', '#ddd', 'white'], ['#eef0f3', '#333', 'black']].forEach(([bg, fg, theme], p) => {
    const top = p * panelH;
    body += `<rect y="${top}" width="${W}" height="${panelH}" fill="${bg}"/>`;
    body += text(`taskbar ${bg} — tray (${theme}) at 1x and 2x, 16/20/24/32 px`, 12, top + 18, fg);
    Object.keys(DOTS).forEach((status, r) => {
      const y = top + 34 + r * 76;
      body += text(status, 12, y + 14, fg);
      let x = 60;
      for (const n of SIZES) { body += img(trayPngs[`${theme}-${status}-${n}`], x, y, n, 1); x += n + 14; }
      x += 20;
      for (const n of SIZES) { body += img(trayPngs[`${theme}-${status}-${n}`], x, y, n, 2); x += 2 * n + 14; }
    });
    const y = top + 350;
    body += text('app icon 16/24/32/48/64/128/256 at 1x, then 16/24/32 at 2x', 12, y - 8, fg);
    let x = 12;
    for (const n of [16, 24, 32, 48, 64, 128, 256]) { body += img(appPngs[n], x, y, n, 1); x += n + 12; }
    for (const n of [16, 24, 32]) { body += img(appPngs[n], x, y, n, 2); x += 2 * n + 12; }
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${2 * panelH}">${body}</svg>`;
}
out('design/contact-sheet.png', png(sheet()));
console.log(`wrote ${Object.keys(trayPngs).length} tray PNGs, ${APP.length} app sizes, icon.ico, design/mark.svg, design/contact-sheet.png`);
