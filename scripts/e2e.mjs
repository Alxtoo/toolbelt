#!/usr/bin/env node
// End-to-end test of the real app (WebView2) over WebDriver: tauri-driver + Microsoft Edge WebDriver.
// `pnpm e2e [--skip-build] [--keep]`. Everything goes under TB_TMP (default G:\tb-tmp), never in the repo:
//   e2e-tools\  tauri-driver and msedgedriver (downloaded once, matching the installed WebView2)
//   target-e2e\ the debug build (CARGO target dir; override with E2E_TARGET_DIR)
//   e2e-data\<run>\  the isolated instance's data (TOOLBELT_DATA_DIR), seeded with fixtures
//   e2e-out\<run>\   screenshots + report.json
// The build is compiled with TOOLBELT_REQUIRE_ISOLATION, so it exits at once without TOOLBELT_DATA_DIR: it can't
// touch the real %APPDATA%\Toolbelt, the Gmail credential, hotkeys, autostart or the network (see SPEC "Isolated
// test instance"). Exit code 0 = every check passed.

import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import zlib from 'node:zlib';

const args = new Set(process.argv.slice(2));
const TMP = process.env.TB_TMP || 'G:\\tb-tmp';
const TOOLS = path.join(TMP, 'e2e-tools');
const TARGET = process.env.E2E_TARGET_DIR || path.join(TMP, 'target-e2e');
const RUN = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
const DATA = path.join(TMP, 'e2e-data', RUN);
const OUT = path.join(TMP, 'e2e-out', RUN);
const EXE = path.join(TARGET, 'debug', 'toolbelt.exe');
const PORT = 4455;
const ROOT = path.resolve(import.meta.dirname, '..');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log('[e2e]', ...a);

// ---------- tools ----------

function webview2Version() {
  if (process.env.E2E_WEBVIEW2_VERSION) return process.env.E2E_WEBVIEW2_VERSION;
  const key = 'Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  for (const k of [`HKLM\\SOFTWARE\\WOW6432Node\\${key}`, `HKCU\\Software\\${key}`]) {
    const r = spawnSync('reg', ['query', k, '/v', 'pv'], { encoding: 'utf8' });
    const m = r.stdout?.match(/pv\s+REG_SZ\s+([\d.]+)/);
    if (m) return m[1];
  }
  throw new Error('WebView2 runtime version not found (set E2E_WEBVIEW2_VERSION)');
}

async function edgeDriver() {
  const ver = webview2Version();
  const dir = path.join(TOOLS, `msedgedriver-${ver}`);
  const exe = path.join(dir, 'msedgedriver.exe');
  if (fs.existsSync(exe)) return exe;
  log(`downloading msedgedriver ${ver}`);
  fs.mkdirSync(dir, { recursive: true });
  const r = await fetch(`https://msedgedriver.microsoft.com/${ver}/edgedriver_win64.zip`);
  if (!r.ok) throw new Error(`msedgedriver ${ver}: HTTP ${r.status}`);
  const zip = path.join(dir, 'edgedriver.zip');
  fs.writeFileSync(zip, Buffer.from(await r.arrayBuffer()));
  // Windows' own bsdtar reads zip files.
  execFileSync(path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe'), ['-xf', zip, '-C', dir]);
  fs.rmSync(zip);
  if (!fs.existsSync(exe)) throw new Error(`msedgedriver.exe missing after extracting into ${dir}`);
  return exe;
}

function tauriDriver() {
  const exe = path.join(TOOLS, 'bin', 'tauri-driver.exe');
  if (fs.existsSync(exe)) return exe;
  log('installing tauri-driver');
  const env = { ...process.env, CARGO_TARGET_DIR: path.join(TMP, 'target-tauri-driver'), CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS: 'fallback' };
  const r = spawnSync('cargo', ['install', 'tauri-driver', '--version', '2.2.0', '--locked', '--root', TOOLS], { env, stdio: 'inherit' });
  if (r.status !== 0) throw new Error('cargo install tauri-driver failed');
  return exe;
}

function build() {
  if (!args.has('--skip-build')) {
    log(`building ${EXE}`);
    const env = { ...process.env, CARGO_TARGET_DIR: TARGET, TOOLBELT_REQUIRE_ISOLATION: '1' };
    const r = spawnSync('pnpm tauri build --debug --no-bundle', { cwd: ROOT, env, stdio: 'inherit', shell: true });
    if (r.status !== 0) throw new Error('build failed');
  }
  // Only a build that refuses to run without TOOLBELT_DATA_DIR is launched (cargo's dep-info records the variable).
  const deps = [];
  const walk = (d, depth) => {
    for (const e of fs.existsSync(d) ? fs.readdirSync(d, { withFileTypes: true }) : []) {
      const p = path.join(d, e.name);
      if (e.isDirectory() && depth > 0) walk(p, depth - 1);
      else if (e.name === 'toolbelt_lib.d') deps.push(p);
    }
  };
  walk(path.join(TARGET, 'debug', 'build'), 3);
  const newest = deps.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
  if (!fs.existsSync(EXE) || !newest || !fs.readFileSync(newest, 'utf8').includes('env-dep:TOOLBELT_REQUIRE_ISOLATION=1')) {
    throw new Error(`${EXE} isn't an isolation-only build: run without --skip-build`);
  }
}

// ---------- fixtures ----------

const LONG_WORDS = 'Supercalifragilistic expialidocious extraordinarily long words that keep going '.repeat(12).trim();
const UNBROKEN = 'https://example.invalid/' + 'averyveryverylongpathsegmentwithoutanybreaks'.repeat(14);
const LONG_PATH = 'C:\\Users\\someone\\' + 'An Extremely Long Folder Name Nested Deep\\'.repeat(8) + 'final-file-name-with-no-spaces-at-all-whatsoever.txt';

/** An RGB PNG; a gradient unless `at(x, y)` gives the pixels (wide, to test images in notes and the clipboard). */
function png(w, h, at = (x, y) => [(x * 255) / w, 90, (y * 255) / h]) {
  const chunk = (type, data) => {
    const b = Buffer.alloc(8 + data.length + 4);
    b.writeUInt32BE(data.length, 0);
    b.write(type, 4, 'ascii');
    data.copy(b, 8);
    b.writeUInt32BE(zlib.crc32(b.subarray(4, 8 + data.length)), 8 + data.length);
    return b;
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr.set([8, 2, 0, 0, 0], 8);
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) raw.set(at(x, y), y * (w * 3 + 1) + 1 + x * 3);
  }
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  return Buffer.concat([sig, chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

// A 5x7 font for the letters of TEXT_IN_IMAGE, one string of rows per letter.
const TEXT_IN_IMAGE = 'HOTEL HOTEL';
const FONT = {
  H: '10001100011000111111100011000110001', O: '01110100011000110001100011000101110', T: '11111001000010000100001000010000100',
  E: '11111100001000011110100001000011111', L: '10000100001000010000100001000011111',
};

/** A picture of TEXT_IN_IMAGE, dark on light: something for the local OCR to read (CB-10). */
function textPng() {
  const k = 8;
  const w = (TEXT_IN_IMAGE.length * 6 + 9) * k, h = 17 * k;
  return png(w, h, (x, y) => {
    const [cx, cy] = [Math.floor(x / k) - 5, Math.floor(y / k) - 5];
    const bit = cy >= 0 && cy < 7 && cx >= 0 && cx % 6 < 5 && FONT[TEXT_IN_IMAGE[Math.floor(cx / 6)]]?.[cy * 5 + (cx % 6)] === '1';
    return bit ? [20, 24, 40] : [246, 244, 236];
  });
}

function seedFiles() {
  fs.mkdirSync(path.join(DATA, 'images'), { recursive: true });
  fs.mkdirSync(OUT, { recursive: true });
  // history_limit 321 marks this config: the run aborts if the app reports anything else (not isolated).
  const overview = ['tools', 'media', 'mail', 'timers', 'scratch', 'clipboard']
    .map((id) => `[[overview]]\nid = "${id}"\nwidth = "${id === 'tools' || id === 'clipboard' ? 'full' : 'half'}"\nshown = true\n`)
    .join('\n');
  fs.writeFileSync(path.join(DATA, 'config.toml'), `history_limit = 321\ncheck_updates = false\ntheme = "subtle"\n\n[modules]\nmail = false\n\n${overview}`);
  const np = (i, playing) => ({
    id: `E2E.Player${i ? '#' + (i + 1) : ''}`,
    title: `${LONG_WORDS} — track ${i + 1}`,
    artist: i ? UNBROKEN : `The ${LONG_WORDS} Orchestra`,
    album: `${LONG_WORDS} (Deluxe Remastered Anniversary Edition)`,
    app: i ? 'An Unusually Long Media Player Application Name' : 'E2E Player',
    playing,
    can_prev: true,
    can_next: true,
    can_play_pause: true,
    can_seek: !i,
    cover: null,
    timeline: { position: 61_000, duration: 3_725_000, updated_at: 0 },
  });
  fs.writeFileSync(path.join(DATA, 'fake-media.json'), JSON.stringify([np(0, true), np(1, false)]));
  const img = png(1400, 90);
  const name = createHash('sha256').update(img).digest('hex') + '.png';
  fs.writeFileSync(path.join(DATA, 'images', name), img);
  return { img, imageName: name };
}

const NOTE = (imageName) => `# ${LONG_WORDS}

${UNBROKEN}

![a wide image](${imageName})

Inline math $e^{i\\pi} + 1 = 0$ and a long display formula:

$$
\\sum_{n=1}^{\\infty} \\frac{1}{n^2} = \\frac{\\pi^2}{6} + \\int_0^1 \\frac{x^{100} + x^{99} + x^{98} + x^{97} + x^{96} + x^{95} + x^{94} + x^{93}}{1 + x^2 + x^4 + x^6 + x^8 + x^{10}} \\, dx
$$

| ${'column '.repeat(6)} | ${UNBROKEN.slice(0, 120)} |
| --- | --- |
| a | b |

\`\`\`
${UNBROKEN}
\`\`\`
`;

/** Rows the app has no command to create: clipboard history (written while the app runs, after its migrations). */
function seedClips(img) {
  const db = new DatabaseSync(path.join(DATA, 'toolbelt.db'));
  db.exec('PRAGMA busy_timeout = 5000'); // the app may be writing
  const add = db.prepare('INSERT INTO clips(kind, text, html, data, pinned, created_at) VALUES (?, ?, ?, ?, ?, ?)');
  const now = Date.now();
  const rows = [
    ['text', UNBROKEN, null, null, 1],
    ['text', `${LONG_WORDS}\n`.repeat(20), null, null, 0],
    ['html', LONG_WORDS, `<p><b>${LONG_WORDS}</b> ${UNBROKEN}</p>`, null, 0],
    ['files', Array.from({ length: 6 }, (_, i) => LONG_PATH.replace('final', `f${i}`)).join('\n'), null, null, 0],
    ['files', LONG_PATH, null, null, 1],
    ['image', 'Image 1400 × 90', null, img, 0],
  ];
  // The oldest one holds a text to find.
  add.run('image', 'Image 600 × 136', null, textPng(), 0, now - 3_600_000);
  for (let i = 0; i < 40; i++) {
    const [kind, text, html, data, pinned] = rows[i % rows.length];
    add.run(kind, i < rows.length ? text : `${i}: ${text}`, html, data, pinned, now - i * 60_000);
  }
  const col = db.prepare('INSERT INTO collections(name) VALUES (?)').run(`Collection ${UNBROKEN}`);
  db.prepare('INSERT INTO collection_items(collection_id, clip_id) SELECT ?, id FROM clips LIMIT 5').run(col.lastInsertRowid);
  const color = db.prepare('INSERT OR IGNORE INTO colors(hex) VALUES (?)');
  for (let i = 0; i < 30; i++) color.run('#' + ((i * 0x1f3a5b) & 0xffffff).toString(16).padStart(6, '0'));
  db.close();
}

// ---------- WebDriver ----------

let sid = null;

async function wd(method, p, body) {
  const r = await fetch(`http://127.0.0.1:${PORT}${p}`, {
    method,
    headers: { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(60_000),
  });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(`${method} ${p}: ${j.value?.message?.split('\n')[0] ?? r.status}`);
  return j.value;
}
const S = (p) => `/session/${sid}${p}`;
const exec = (script, ...a) => wd('POST', S('/execute/sync'), { script, args: a });
/** Runs `body` (with `done` in scope) and waits for done(value). */
const execAsync = (body, ...a) => wd('POST', S('/execute/async'), { script: `const done = arguments[arguments.length - 1]; ${body}`, args: a });
const invoke = async (cmd, a = {}) => {
  const r = await execAsync('window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1]).then((v) => done({ ok: v }), (e) => done({ err: String(e) }))', cmd, a);
  return r;
};
const cdp = (cmd, params = {}) => wd('POST', S('/ms/cdp/execute'), { cmd, params });
// The element reference is the value's only key.
const find = async (using, value) => Object.values(await wd('POST', S('/element'), { using, value }))[0];
const click = async (el) => wd('POST', S(`/element/${el}/click`), {});

async function waitFor(what, fn, ms = 10_000) {
  const end = Date.now() + ms;
  for (;;) {
    const v = await fn().catch(() => null);
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(200);
  }
}

// Installed before the app's scripts on every load: uncaught errors and unhandled rejections, failed resources.
const COLLECTOR = `window.__e2e = { errors: [] };
// Chromium's "ResizeObserver loop" notice is no error: the rest of the observations come one frame later.
addEventListener('error', (e) => /^ResizeObserver loop/.test(e.message) || __e2e.errors.push(e instanceof ErrorEvent ? 'uncaught: ' + e.message : 'failed to load: ' + (e.target?.src || e.target?.href || e.target?.tagName)), true);
addEventListener('unhandledrejection', (e) => __e2e.errors.push('unhandled rejection: ' + (e.reason?.message ?? e.reason)));`;

// Layout check, run in the page: anything that reaches past the window, and horizontal scrollbars inside the page.
const LAYOUT = `
const vw = document.documentElement.clientWidth;
const de = document.documentElement;
const fail = [], warn = [];
const desc = (el) => el instanceof SVGElement && el.ownerSVGElement ? 'icon in ' + desc(el.closest('svg').parentElement) :
  el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + [...el.classList].filter((c) => !c.startsWith('svelte-')).map((c) => '.' + c).join('') +
  ' "' + (el.innerText || el.value || '').trim().replace(/\\s+/g, ' ').slice(0, 50) + '"';
const inside = (r) => r.right <= vw + 1 && r.left >= -1;
if (de.scrollWidth > de.clientWidth + 1 || document.body.scrollWidth > vw + 1) fail.push('page scrolls horizontally: scrollWidth ' + Math.max(de.scrollWidth, document.body.scrollWidth) + ' > ' + vw);
const reported = new Set();
// Code blocks, the editor's scroller and tables may scroll on purpose.
const MAY_SCROLL = 'pre, pre *, .cm-scroller, .katex-display, table, .table-wrap, textarea';
for (const el of document.body.querySelectorAll('*')) {
  const r = el.getBoundingClientRect();
  if (!r.width || !r.height) continue;
  const cs = getComputedStyle(el);
  if (cs.visibility === 'hidden') continue;
  let parent = el.parentElement, under = false;
  for (let a = parent; a; a = a.parentElement) if (reported.has(a)) under = true;
  if (!inside(r) && !under) {
    let clip = null;
    for (let a = parent; a && !clip; a = a.parentElement) if (getComputedStyle(a).overflowX !== 'visible') clip = a;
    if (!clip || !inside(clip.getBoundingClientRect())) {
      reported.add(el);
      fail.push('past the window (' + Math.round(r.left) + '..' + Math.round(r.right) + ' of ' + vw + '): ' + desc(el));
    }
  }
  if ((cs.overflowX === 'auto' || cs.overflowX === 'scroll') && el.scrollWidth > el.clientWidth + 1 && !el.matches(MAY_SCROLL)) {
    fail.push('horizontal scrollbar (' + el.scrollWidth + ' > ' + el.clientWidth + '): ' + desc(el));
  }
  // A list or text field squeezed to nothing fits the window but can't be used.
  if (r.width < 40 && el.matches('[role=listbox], select, textarea, .cm-editor, input:not([type=checkbox], [type=radio], [type=range], [type=color])')) {
    fail.push('squeezed to ' + Math.round(r.width) + ' px: ' + desc(el));
  }
  // Text cut without an ellipsis: not a failure, listed for review.
  if ((cs.overflowX === 'hidden' || cs.overflowX === 'clip') && cs.textOverflow !== 'ellipsis' && el.scrollWidth > el.clientWidth + 1 &&
      [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) && warn.length < 8) {
    warn.push('text cut without ellipsis: ' + desc(el));
  }
}
return { fail, warn, errors: window.__e2e ? window.__e2e.errors.splice(0) : ['error collector missing'], size: [vw, innerHeight] };`;

// ---------- the run ----------

const results = [];
function record(name, r, extra = []) {
  const fail = [...(r.fail || []), ...(r.errors || []).map((e) => 'JS ' + e), ...extra];
  results.push({ name, ok: !fail.length, fail, warn: r.warn || [] });
  console.log(`${fail.length ? 'FAIL' : 'ok  '} ${name}${fail.length ? '\n       ' + fail.join('\n       ') : ''}${r.warn?.length ? '\n       (review) ' + r.warn.join('\n       (review) ') : ''}`);
}

async function shot(name) {
  fs.writeFileSync(path.join(OUT, `${name}.png`), Buffer.from(await wd('GET', S('/screenshot')), 'base64'));
}

/** Lets the page settle: lazy chunks, images, fonts, transitions. */
async function settle() {
  await execAsync(`Promise.race([Promise.all([document.fonts.ready, ...[...document.images].map((i) => i.complete || new Promise((r) => (i.onload = i.onerror = r)))]),
    new Promise((r) => setTimeout(r, 3000))]).then(() => setTimeout(done, 400));`);
}

async function check(name) {
  await settle();
  const r = await exec(LAYOUT);
  await shot(name);
  record(name, r);
  return r;
}

async function windows() {
  const map = {};
  for (const h of await wd('GET', S('/window/handles'))) {
    await wd('POST', S('/window'), { handle: h });
    map[await exec('return ["flyout", "quick"].find((l) => document.body.classList.contains(l)) ?? "main"')] = h;
  }
  return map;
}
const use = (h) => wd('POST', S('/window'), { handle: h });
const resize = (width, height) => wd('POST', S('/window/rect'), { width, height });

async function navTo(name) {
  // textContent, not innerText: the labels are hidden in the collapsed rail.
  const found = await exec(`const b = [...document.querySelectorAll('nav button')].find((b) => b.textContent.trim() === arguments[0]);
    b?.click(); return !!b;`, name);
  if (!found) throw new Error(`no "${name}" in the sidebar`);
  await waitFor(`${name} page`, () => exec('return document.querySelector("nav button[aria-current=page]")?.textContent.trim() === arguments[0]', name));
  if (name === 'Scratchpad') await waitFor('the editor', () => exec('return !!document.querySelector(".cm-editor")'));
}

async function seed(imageName) {
  const ok = async (cmd, a) => {
    const r = await invoke(cmd, a);
    if (r.err !== undefined) throw new Error(`${cmd}: ${r.err}`);
    return r.ok;
  };
  await ok('scratch_set', { text: NOTE(imageName) });
  for (let i = 0; i < 6; i++) {
    const id = await ok('note_create', { text: i % 2 ? NOTE(imageName) : `${LONG_WORDS} ${i}\n\n${UNBROKEN}` });
    if (i === 0) await ok('note_rename', { id, title: UNBROKEN.slice(0, 200) });
  }
  for (const [ms, label] of [[3_600_000, LONG_WORDS], [90_000, UNBROKEN], [86_400_000 * 3, 'short']]) await ok('timer_create', { ms, at: null, label: label.slice(0, 200) });
  await ok('timer_create', { ms: null, at: [23, 59], label: `Alarm ${LONG_WORDS}`.slice(0, 200) });
  for (let i = 0; i < 80; i++) {
    const expr = i === 0 ? `${'9'.repeat(40)} km to mi` : `${i} ${['km to mi', 'kg in lb', 'f in c', 'mb to kib'][i % 4]}`;
    await ok('convert_record', { expr, result: `${(i * 1.2345).toFixed(4)} ${'units'.repeat(i ? 1 : 30)}`, copy: String(i), replace: null });
  }
  for (let i = 0; i < 9; i++) await ok('snippet_save', { id: null, name: i ? `Snippet ${i + 1}` : LONG_WORDS.slice(0, 60).trim(), text: i ? `Kind regards,\nE2E ${i + 1}` : `${UNBROKEN}\n${LONG_WORDS}` });
  for (let i = 0; i < 8; i++) {
    await ok('color_save', { id: null, hex: '#' + ((i * 0x2468ac) & 0xffffff).toString(16).padStart(6, '0'), name: i % 2 ? 'x'.repeat(100) : LONG_WORDS.slice(0, 100) });
  }
}

async function main() {
  if (process.platform !== 'win32') throw new Error('Windows only');
  build();
  const native = await edgeDriver();
  const driver = tauriDriver();
  const { img, imageName } = seedFiles();
  log(`data ${DATA}\n      out  ${OUT}`);
  const env = { ...process.env, TOOLBELT_DATA_DIR: DATA };
  const td = spawn(driver, ['--port', String(PORT), '--native-port', String(PORT + 1), '--native-driver', native], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  td.stdout.on('data', () => {}); // the app's own output: not part of the result
  td.stderr.on('data', () => {});
  try {
    await waitFor('tauri-driver', () => wd('GET', '/status'), 15_000);
    const s = await wd('POST', '/session', { capabilities: { alwaysMatch: { browserName: 'wry', 'tauri:options': { application: EXE } } } });
    sid = s.sessionId;
    await waitFor('the three windows', async () => (await wd('GET', S('/window/handles'))).length === 3 && (await wd('GET', S('/url'))).startsWith('http'), 30_000);
    let win = await windows();
    await use(win.main);
    await waitFor('the app', () => exec('return document.readyState === "complete" && !!window.__TAURI_INTERNALS__'));

    // Isolation first: this is the seeded config, mail never started, Gmail account commands refused.
    const st = await invoke('get_settings');
    const mail = await invoke('mail_status');
    const save = await invoke('mail_save', { email: 'e2e@example.invalid', password: 'notarealpassword' });
    const forget = await invoke('mail_forget');
    const iso = [];
    if (st.ok?.history_limit !== 321) throw new Error(`not the isolated config (history_limit ${st.ok?.history_limit}): stopping`);
    if (st.ok.modules?.mail !== false || st.ok.check_updates !== false || st.ok.start_with_windows !== false) iso.push('mail/updates/autostart not forced off: ' + JSON.stringify(st.ok));
    if (mail.ok?.configured !== false || mail.ok?.state !== 'off') iso.push('mail status: ' + JSON.stringify(mail));
    for (const [n, r] of [['mail_save', save], ['mail_forget', forget]]) if (!/isolated test instance/.test(r.err ?? '')) iso.push(`${n} not refused: ${JSON.stringify(r)}`);
    if (!fs.existsSync(path.join(DATA, 'webview2'))) iso.push('WebView2 data is not in the test folder');
    record('isolation', {}, iso);

    await seed(imageName);
    seedClips(img);
    // CB-9, CB-10: rows written behind the app's back are picked up when the setting is turned off and on again.
    for (const on of [false, true]) await invoke('save_settings', { patch: { clipboard_ocr: on } });
    // Reload the windows with the error collector in place before the app's scripts run.
    for (const h of [win.main, win.flyout, win.quick]) {
      await use(h);
      await cdp('Page.addScriptToEvaluateOnNewDocument', { source: COLLECTOR });
      await exec('location.reload()');
    }
    await sleep(1500);
    win = await waitFor('windows after reload', async () => {
      const w = await windows();
      return w.main && w.flyout && w.quick && w;
    });
    await use(win.main);
    await waitFor('the main page', () => exec('return !!document.querySelector("nav button") && !!window.__e2e'));
    await invoke('open_main', { view: 'overview' });

    const pages = ['Overview', 'Clipboard', 'Timers', 'Media', 'Scratchpad', 'Colors', 'Convert', 'About', 'Settings'];
    const absent = await exec('return [...document.querySelectorAll("nav button")].some((b) => b.innerText.trim() === "Codes")');
    record('Codes hidden while mail is off', {}, absent ? ['Codes is in the sidebar'] : []);
    for (const [w, h] of [[640, 400], [900, 560]]) {
      await resize(w, h);
      for (const p of pages) {
        try {
          await navTo(p);
          await check(`main ${w}x${h} ${p}`);
        } catch (e) {
          record(`main ${w}x${h} ${p}`, {}, [e.message]);
        }
      }
    }

    // Interactions at the minimum size.
    await resize(640, 400);
    await navTo('Convert');
    const input = await find('css selector', 'input[role=combobox]');
    await click(input);
    await wd('POST', S(`/element/${input}/value`), { text: '10 k' });
    const sug = await waitFor('suggestions', () => exec('const l = document.querySelector("#convert-suggestions"); return l && !l.hidden && l.querySelectorAll("[role=option]").length'), 5000).catch(() => 0);
    const r1 = await check('main 640x400 Convert typing');
    record('Convert suggests units', {}, sug ? [] : ['no suggestion list after typing "10 k"']);
    await wd('POST', S(`/element/${input}/clear`), {});
    void r1;

    await navTo('Overview');
    await click(await find('xpath', "//button[normalize-space(.)='Edit layout']"));
    const editing = await waitFor('edit mode', () => exec('return !!document.querySelector(".grid.editing") && !!document.querySelector("[aria-label^=\'Hide \']")'), 5000).catch(() => false);
    await check('main 640x400 Overview editing');
    await click(await find('xpath', "//button[normalize-space(.)='Cancel']"));
    const left = await waitFor('edit mode off', () => exec('return !document.querySelector(".grid.editing")'), 5000).catch(() => false);
    record('Overview Edit layout toggles', {}, [editing ? null : 'Edit layout did not enter edit mode', left ? null : 'Cancel did not leave edit mode'].filter(Boolean));

    // Images in the background: a thumbnail each, then the text in them (one image a second).
    const found = await waitFor('the text in the image', async () => (await invoke('clip_list', { query: 'hotel', filter: 'recent' })).ok?.[0], 45_000).catch(() => null);
    const detail = found && (await invoke('clip_detail', { id: found.id })).ok;
    const imgBad = found?.kind === 'image' && /hotel/i.test(found.found) && /hotel/i.test(detail?.[2]) ? [] : [JSON.stringify({ found, detail })];
    const thumbs = await waitFor('every thumbnail', async () => {
      const all = (await invoke('clip_list', { query: '', filter: 'recent' })).ok.filter((c) => c.kind === 'image');
      for (const c of all) if ((await invoke('clip_thumb', { id: c.id })).err !== undefined) return false;
      return all.length;
    }, 30_000).catch((e) => e.message);
    if (thumbs !== 7) imgBad.push(`thumbnails: ${thumbs} of 7`);
    // Encryption at rest: what was read or written is nowhere in the data folder in plain (the seeded rows are images).
    const plain = [];
    const scan = (d) => {
      for (const e of fs.readdirSync(d, { withFileTypes: true })) {
        const p = path.join(d, e.name);
        if (e.isDirectory()) e.name !== 'webview2' && scan(p);
        else if (/HOTEL|Kind regards|Snippet 2/i.test(fs.readFileSync(p, 'latin1'))) plain.push(`${e.name} holds it in plain`);
      }
    };
    scan(DATA);
    record('image thumbnails and text, sealed', {}, [...imgBad, ...plain]);

    /** Thumbnails drawn on screen: count and box sizes. */
    const pics = () => exec(`return [...document.querySelectorAll('.thumb img')].filter((i) => i.complete && i.naturalWidth).map((i) => { const r = i.getBoundingClientRect(); return r.width + 'x' + r.height; });`);
    const type = async (sel, text) => {
      const el = await find('css selector', sel);
      // Ctrl+A, Backspace: WebDriver's own clear sends no input event, so the page would keep the old search.
      await wd('POST', S(`/element/${el}/value`), { text: '\uE009a\uE000\uE003' + text });
    };
    for (const mode of ['dark', 'light']) {
      await use(win.main);
      await invoke('save_settings', { patch: { mode } });
      await resize(900, 560);
      await navTo('Overview');
      await exec(`document.querySelector('.thumb')?.scrollIntoView()`);
      await check(`overview ${mode} recent clips`);
      await navTo('Clipboard');
      const bad = [];
      const list = await waitFor('thumbnails', async () => (await pics()).length && pics(), 5000).catch(() => []);
      if (!list.length || list.some((s) => s !== '28x20')) bad.push(`Clipboard page thumbnails: ${list}`);
      await check(`clipboard ${mode} list`);
      await type('.center input.search', 'hotel');
      await waitFor('the image found by its text', () => exec(`return /Text in image: .*HOTEL/i.test(document.querySelector('.row .found')?.innerText) && /HOTEL/i.test(document.querySelector('.preview pre')?.innerText)`), 5000).catch((e) => bad.push(e.message));
      await check(`clipboard ${mode} text in image`);
      await type('.center input.search', '');

      // Snippets: list, order by keyboard, edit, a refused save, delete in two steps.
      await click(await find('xpath', "//nav//button[contains(., 'Snippets')]"));
      const names = () => exec(`return [...document.querySelectorAll('.center .row .body > :first-child')].map((e) => e.textContent)`);
      await waitFor('the snippets', async () => (await names()).length === 9, 5000).catch((e) => bad.push(e.message));
      await check(`snippets ${mode} list`);
      const before = await names();
      const press = (sel, key) => exec(`const e = document.querySelector(arguments[0]); e.focus(); e.dispatchEvent(new KeyboardEvent('keydown', { key: arguments[1], bubbles: true, cancelable: true }))`, sel, key);
      await press('.center .row:nth-child(1) .grip', 'ArrowDown');
      await waitFor('the new order', async () => (await invoke('snippet_list', { query: '' })).ok[1].name === before[0] && (await names())[1] === before[0], 5000).catch((e) => bad.push(e.message));
      await press('.center .row:nth-child(2) .grip', 'ArrowUp');
      await waitFor('the old order', async () => (await invoke('snippet_list', { query: '' })).ok[0].name === before[0], 5000).catch((e) => bad.push(e.message));
      await click(await find('xpath', "//button[normalize-space(.)='New']"));
      await type('.form input', `Added ${mode}`);
      await type('.form textarea', 'first line\nsecond line');
      await check(`snippets ${mode} new`);
      await click(await find('xpath', "//button[normalize-space(.)='Save']"));
      await waitFor('the saved snippet', () => exec(`return document.querySelector('aside .name')?.innerText === arguments[0] && document.querySelector('aside pre')?.innerText === 'first line\\nsecond line'`, `Added ${mode}`), 5000).catch((e) => bad.push(e.message));
      await click(await find('xpath', "//aside//button[normalize-space(.)='Delete']"));
      if ((await names()).length !== 10) bad.push('one click deleted a snippet');
      await click(await find('xpath', "//button[normalize-space(.)='Click again to delete']"));
      await waitFor('the deletion', async () => (await names()).length === 9, 5000).catch((e) => bad.push(e.message));
      record(`thumbnails and snippets ${mode}`, {}, bad);

      await use(win.flyout);
      await resize(380, 560);
      const all = () => exec(`return document.querySelectorAll('.list .item').length > 5`);
      const lost = [];
      await waitFor('the whole list', all, 5000).catch((e) => lost.push(e.message));
      const fly = await waitFor('flyout thumbnails', async () => (await pics()).length && pics(), 5000).catch(() => []);
      await check(`flyout ${mode} thumbnails`);
      await type('input.search', 'hotel');
      await waitFor('the found image', () => exec(`return /Text in image: .*HOTEL/i.test(document.querySelector('.list .meta')?.innerText)`), 5000).catch((e) => fly.push(e.message));
      await check(`flyout ${mode} text in image`);
      await type('input.search', '');
      await waitFor('the whole list after a search', all, 5000).catch((e) => lost.push(e.message));
      record(`flyout thumbnails ${mode}`, {}, fly.length && fly.every((p) => p === '40x30') ? lost : [`${fly}`, ...lost]);
    }
    await use(win.main);
    await resize(640, 400);
    await navTo('Clipboard');
    await click(await find('xpath', "//nav//button[contains(., 'Snippets')]"));
    await check('main 640x400 Snippets');
    await click(await find('xpath', "//button[normalize-space(.)='New']"));
    await check('main 640x400 Snippets new');
    await click(await find('xpath', "//button[normalize-space(.)='Cancel']"));
    await navTo('Settings');
    await click(await find('css selector', '#tab-clipboard'));
    await check('main 640x400 Settings Clipboard');
    // Turning it off wipes every text found.
    await invoke('save_settings', { patch: { clipboard_ocr: false } });
    const wiped = (await invoke('clip_list', { query: 'hotel', filter: 'recent' })).ok;
    record('turning off text in images wipes it', {}, wiped?.length === 0 ? [] : [JSON.stringify(wiped)]);

    // Flyout at its 380 px width, with and without a search.
    await use(win.flyout);
    await resize(380, 560);
    await check('flyout 380x560');
    const search = await find('css selector', 'input.search');
    await wd('POST', S(`/element/${search}/value`), { text: '10 km to mi' });
    await check('flyout 380x560 convert search');
    await wd('POST', S(`/element/${search}/clear`), {});
    await wd('POST', S(`/element/${search}/value`), { text: 'averyvery' });
    await check('flyout 380x560 clipboard search');
    await wd('POST', S(`/element/${search}/clear`), {});

    // The search bar (FL-3). Enter is only pressed on rows that never write the real clipboard: no clip, no conversion;
    // the flyout isn't open, so a snippet's paste has no session and does nothing.
    const ENTER = '\uE007', UP = '\uE013';
    const list = () => exec(`return [...document.querySelectorAll('.list .item')].map((e) => ({ text: e.querySelector('.text').textContent, meta: e.querySelector('.meta').textContent, sel: e.classList.contains('sel') }))`);
    const until = (what, fn) => waitFor(what, async () => { const l = await list(); return fn(l) && l; }, 5000);
    const box = () => exec('return document.querySelector("input.search").value');
    const running = async () => (await invoke('timer_list')).ok.filter((t) => t.state === 'active').map((t) => t.label);
    await use(win.main); // the flyout can't create notes
    const noteA = (await invoke('note_create', { text: 'Zebra crossing\n\nstripes veille ' + 'and more '.repeat(60) })).ok;
    const noteB = (await invoke('note_create', { text: 'Packing list\n\n' + 'socks '.repeat(60) + 'okapi ' + 'shoes '.repeat(60) })).ok;
    for (const mode of ['dark', 'light']) {
      const bad = [];
      const step = async (name, fn) => { try { await fn(); } catch (e) { bad.push(`${name}: ${e.message}`); } };
      const want = (ok, what) => { if (!ok) throw new Error(what); };
      await use(win.main);
      await invoke('save_settings', { patch: { mode } });
      await use(win.flyout);
      await waitFor(`${mode} mode`, () => exec('return document.documentElement.dataset.mode === arguments[0]', mode), 5000);
      const before = await running();
      await step('timer', async () => {
        await type('input.search', '25m thé vert');
        const l = await until('the timer row', (l) => l[0]?.text === 'Start timer · 25 min · thé vert');
        want(l[0].sel && l.filter((r) => r.sel).length === 1, 'it is not the preselected row');
        want((await running()).length === before.length, 'typing created a timer');
        await check(`bar ${mode} timer`);
        await type('input.search', `25m thé vert${ENTER}${ENTER}`); // before its row shows, and pressed twice
        await waitFor('the timer', async () => (await running()).length > before.length, 5000);
        await waitFor('the confirmation', () => exec(`return document.querySelector('.done')?.innerText.trim() === 'Timer started · 25 min · thé vert'`), 3000);
        await check(`bar ${mode} timer started`);
        want((await box()) === '', 'the box is not empty');
        want((await running()).filter((x) => x === 'thé vert').length === 1, 'not exactly one timer');
        for (const t of (await invoke('timer_list')).ok) if (t.label === 'thé vert' && t.state === 'active') await invoke('timer_cancel', { id: t.id });
      });
      await step('alarm', async () => {
        await type('input.search', '7:30 weekdays réveil');
        await until('the alarm row', (l) => /^Set alarm · .*7:30.* · Weekdays · réveil$/.test(l[0]?.text) && l[0].sel);
        await check(`bar ${mode} alarm`);
        await type('input.search', '14:30 paris to tokyo');
        await until('the conversion first', (l) => l[0]?.text.startsWith('= ') && l[0].sel && l[1]?.text.startsWith('Set alarm'));
      });
      await step('tool', async () => {
        await type('input.search', 'veille');
        await until('Keep awake', (l) => l[0]?.text === 'Keep awake' && l[0].sel && /turn on/.test(l[0].meta));
        await check(`bar ${mode} tool`);
        await type('input.search', `veille${ENTER}`);
        await waitFor('awake on', async () => (await invoke('awake_get')).ok === true, 5000);
        await type('input.search', 'veille');
        await until('its state', (l) => /turn off/.test(l[0]?.meta));
        await type('input.search', `veille${ENTER}`);
        await waitFor('awake off', async () => (await invoke('awake_get')).ok === false, 5000);
      });
      await step('clips keep Enter', async () => {
        await type('input.search', 'keep');
        const l = await until('a tool above the clips', (l) => l[0]?.text === 'Keep awake' && l.length > 5);
        const clip = l.findIndex((r) => r.sel);
        want(clip > 0 && /ago|just now/.test(l[clip].meta) && !/ago|just now/.test(l[clip - 1].meta), 'the first clip is not the preselected row');
        await check(`bar ${mode} first clip preselected`);
        // However many rows are above it, the preselected one is on screen.
        await resize(380, 380);
        await type('input.search', 'keep');
        await until('the rows again', (n) => n.length > 5 && n[clip].sel);
        await check(`bar ${mode} selection in sight`);
        const out = await exec(`const l = document.querySelector('.list').getBoundingClientRect(), r = document.querySelector('.list .sel').getBoundingClientRect(); return r.top < l.top - 1 || r.bottom > l.bottom + 1`);
        await resize(380, 560);
        want(!out, 'the preselected row is out of sight');
        await wd('POST', S(`/element/${await find('css selector', 'input.search')}/value`), { text: UP });
        await until('the group above the clips', (l) => l[clip - 1].sel);
      });
      await step('keys on a button', async () => {
        await type('input.search', 'keep');
        const l = await until('several rows', (l) => l.length > 5);
        const button = await find('css selector', 'button.awake');
        const press = async (keys) => wd('POST', S(`/element/${button}/value`), { text: keys });
        await press(ENTER);
        await waitFor('the button pressed by Enter', async () => (await invoke('awake_get')).ok === true, 3000);
        await press(' ');
        await waitFor('the button pressed by Space', async () => (await invoke('awake_get')).ok === false, 3000);
        const now = await list();
        want(now.findIndex((r) => r.sel) === l.findIndex((r) => r.sel) && (await box()) === 'keep', 'the list took a key of the button');
        // An arrow is the list's, and takes the focus off the button.
        await press('\uE015');
        await until('the arrow from a button', (n) => n.findIndex((r) => r.sel) === l.findIndex((r) => r.sel) + 1);
        want(await exec('return document.activeElement === document.body'), 'the button kept the focus');
        // Focus on nothing in particular: the shortcuts still work.
        await exec(`document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }))`);
        await until('the arrow from the body', (n) => n.findIndex((r) => r.sel) === l.findIndex((r) => r.sel) + 2);
      });
      await step('old rows', async () => {
        await type('input.search', '');
        const old = await until('the clips', (l) => l.length > 5);
        const ids = async () => (await invoke('clip_list', { query: '', filter: 'recent' })).ok.map((c) => c.id).join();
        const clips = await ids();
        // One task: the answer can't come between the typing and the actions on the rows still there.
        const seen = await execAsync(`const box = document.querySelector('input.search'); box.focus(); box.value = 'veille';
          box.dispatchEvent(new Event('input', { bubbles: true }));
          (async () => {
            for (let i = 0; i < 20; i++) await Promise.resolve();
            const row = document.querySelectorAll('.list .item')[1], text = row.innerText;
            const key = (key, o) => box.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...o }));
            row.click(); row.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); row.querySelector('.del').click();
            key('ArrowDown'); key('Delete'); key('p', { ctrlKey: true }); key('Enter');
            done(text);
          })();`);
        want(seen.includes(old[1].text.trim().slice(0, 20)), 'the old rows were gone already: ' + seen);
        await waitFor('the queued Enter on the new preselected row', async () => (await invoke('awake_get')).ok === true, 5000);
        await invoke('awake_set', { on: false });
        want((await ids()) === clips, 'an old row was deleted');
      });
      await step('snippet', async () => {
        await type('input.search', 'kind regards');
        await until('three snippets', (l) => l.length === 3 && l[0].sel && l.every((r) => /^Snippet · Enter to paste · Kind regards/.test(r.meta)));
        await check(`bar ${mode} snippet`);
        const id = (await invoke('flyout_search', { query: 'kind regards' })).ok.snippets[0].id;
        const [closed, missing] = [await invoke('snippet_paste', { id, session: 0 }), await invoke('snippet_paste', { id: 999999, session: 0 })];
        want(closed.err === undefined && /no longer exists/.test(missing.err), JSON.stringify({ closed, missing }));
      });
      await step('note', async () => {
        await use(win.main);
        await navTo('Overview');
        await use(win.flyout);
        await type('input.search', 'okapi');
        await until('the note', (l) => l[0]?.text === 'Packing list' && l[0].sel && /Enter to open · ….*okapi/.test(l[0].meta));
        await check(`bar ${mode} note`);
        const got = (await invoke('flyout_search', { query: 'okapi' })).ok.notes;
        want(got.length === 1 && got[0].excerpt.length <= 80 && Object.keys(got[0]).sort().join() === 'excerpt,id,title', JSON.stringify(got));
        want(!(await invoke('flyout_search', { query: 'o' })).ok.notes.length, 'one character finds notes');
        await type('input.search', `okapi${ENTER}`);
        await use(win.main);
        await waitFor('the note in the main window', () => exec(`return document.querySelector('.editor h3')?.textContent === 'Packing list' && !!document.querySelector('.cm-content')`), 5000);
        await check(`bar ${mode} note opened`);
      });
      await use(win.flyout);
      await type('input.search', '');
      record(`search bar ${mode}`, {}, bad);
    }
    // Opening a note while another one has unsaved typing: saved first; if it can't be, the note and the typing stay.
    {
      const bad = [];
      await use(win.main);
      const heading = () => exec(`return document.querySelector('.editor h3')?.textContent`);
      const editor = async (text) => {
        await waitFor('the editor', () => exec('return !!document.querySelector(".cm-content")'));
        await wd('POST', S(`/element/${await find('css selector', '.cm-content')}/value`), { text });
      };
      try {
        await invoke('open_main', { view: `scratch:${noteB}` });
        await waitFor('note B', async () => (await heading()) === 'Packing list', 5000);
        await editor('typed-1 ');
        await invoke('open_main', { view: `scratch:${noteA}` });
        await waitFor('note A', async () => (await heading()) === 'Zebra crossing', 5000);
        if (!(await invoke('note_get', { id: noteB })).ok.includes('typed-1')) bad.push('the typing was not saved');
        const lock = new DatabaseSync(path.join(DATA, 'toolbelt.db'));
        lock.exec('PRAGMA busy_timeout = 5000');
        lock.exec('BEGIN IMMEDIATE'); // every save fails meanwhile
        try {
          await editor('typed-2 ');
          await invoke('open_main', { view: `scratch:${noteB}` });
          await waitFor('the error', () => exec(`return !!document.querySelector('.editor .error')?.textContent`), 20_000);
          const text = await exec(`return document.querySelector('.cm-content').textContent`);
          if ((await heading()) !== 'Zebra crossing' || !text.includes('typed-2')) bad.push(`a failed save lost the note: ${await heading()}`);
          await check('main note kept after a failed save');
        } finally {
          lock.exec('ROLLBACK');
        }
        // The editor goes away with its page while saves are refused: back on the note, the text is there with its error.
        lock.exec(`CREATE TRIGGER refuse_notes BEFORE UPDATE ON notes BEGIN SELECT RAISE(FAIL, 'refused'); END`);
        try {
          await navTo('Overview');
          await invoke('open_main', { view: `scratch:${noteA}` });
          await waitFor('the typing kept in memory', () => exec(`return !!document.querySelector('.cm-content')?.textContent.includes('typed-2') && document.querySelector('.editor .error')?.textContent === 'refused'`), 15_000);
          if ((await invoke('note_get', { id: noteA })).ok.includes('typed-2')) bad.push('the refused text was saved');
        } finally {
          lock.exec('DROP TRIGGER refuse_notes');
          lock.close();
        }
        await invoke('open_main', { view: 'scratch' });
        await waitFor('the scratchpad', async () => (await heading()) === 'Scratchpad', 20_000);
        if (!(await invoke('note_get', { id: noteA })).ok.includes('typed-2')) bad.push('the typing was not saved on the second try');
        for (const view of ['scratch:1x', 'nope']) if ((await invoke('open_main', { view })).err === undefined) bad.push(`view ${view} accepted`);
      } catch (e) {
        bad.push(e.message);
      }
      record('opening a note saves the one being typed', {}, bad);
      await use(win.flyout);
    }

    // The recent copies menu at its real size (10 copies, 8 snippets), told it is shown the way Rust does it; the window itself stays
    // hidden. No row is ever hovered or clicked: that writes the user's real clipboard.
    const quickShown = async (on) => {
      await use(win.main);
      const r = await invoke('plugin:event|emit_to', { target: { kind: 'AnyLabel', label: 'quick' }, event: 'window-visible', payload: on });
      if (r.err !== undefined) throw new Error(`emit_to quick: ${r.err}`);
      await use(win.quick);
    };
    const rows = () => exec('return document.querySelectorAll("button.row").length');
    await use(win.quick);
    await resize(300, 523);
    const early = await rows();
    for (const mode of ['dark', 'light']) {
      await use(win.main);
      await invoke('save_settings', { patch: { mode } });
      await quickShown(true);
      await waitFor('the recent copies', rows, 5000).catch(() => 0);
      await waitFor(`${mode} mode`, () => exec('return document.documentElement.dataset.mode === arguments[0]', mode), 5000);
      await waitFor('menu thumbnails', async () => (await pics()).length, 5000).catch(() => 0);
      const r = await check(`quick 300x523 ${mode}`);
      const fit = await exec(`const b = [...document.querySelectorAll('button.row')].map((e) => e.getBoundingClientRect());
        return { n: b.length, heights: [...new Set(b.map((r) => r.height))], top: b[0]?.top, bottom: b.at(-1)?.bottom, gap: b[10]?.top - b[9]?.bottom, pics: document.querySelectorAll('.row .thumb img').length, vh: innerHeight, text: document.body.innerText };`);
      const bad = [];
      if (r.size.join() !== '300,523') bad.push(`page is ${r.size.join('x')}, not 300x523`);
      if (fit.n !== 18 || fit.gap !== 9 || fit.pics !== 1 || fit.heights.join() !== '28' || fit.top !== 5 || fit.bottom !== fit.vh - 5) bad.push('rows do not fill the menu: ' + JSON.stringify({ ...fit, text: undefined }));
      if (fit.text.includes('C:\\') || !/Image 1400 × 90 · /.test(fit.text)) bad.push('file names or image times missing: ' + fit.text);
      if (!/Snippet 8/.test(fit.text) || /Snippet 9/.test(fit.text)) bad.push('not the first 8 snippets: ' + fit.text);
      await quickShown(false);
      const left = await waitFor('an empty menu', async () => (await rows()) === 0, 5000).catch(() => false);
      if (early || !left) bad.push('rows are kept while the menu is closed');
      record(`quick rows ${mode}`, {}, bad);
    }
    await use(win.main);
    await invoke('save_settings', { patch: { mode: 'system' } });

    // Codes: turn the module on in Settings (the page appears at once; the module itself would start only at the next launch).
    await use(win.main);
    const cur = (await invoke('get_settings')).ok;
    const saved = await invoke('save_settings', { patch: { modules: { ...cur.modules, mail: true } } });
    if (saved.err !== undefined) record('enable Codes', {}, [`save_settings: ${JSON.stringify(saved.err)}`]);
    for (const [w, h] of [[640, 400], [900, 560]]) {
      await resize(w, h);
      try {
        await navTo('Codes');
        await check(`main ${w}x${h} Codes`);
        await navTo('Overview');
        await check(`main ${w}x${h} Overview with Codes`);
      } catch (e) {
        record(`main ${w}x${h} Codes`, {}, [e.message]);
      }
    }
    const after = await invoke('mail_status');
    record('mail never configured from Credential Manager', {}, after.ok?.configured === false && after.ok?.state === 'off' ? [] : [JSON.stringify(after)]);
    await use(win.flyout);
    await check('flyout 380x560 with Codes');
  } finally {
    if (sid) await wd('DELETE', S('')).catch((e) => log('closing the session:', e.message));
    td.kill();
    // The test build only, by exact path (never the installed Toolbelt).
    spawnSync('powershell', ['-NoProfile', '-Command', 'Get-Process toolbelt -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:E2E_EXE } | Stop-Process -Force'], {
      env: { ...process.env, E2E_EXE: EXE },
    });
    fs.writeFileSync(path.join(OUT, 'report.json'), JSON.stringify(results, null, 2));
    // A folder WebView2 still holds is only left behind: throwing here would hide the error that ended the run.
    try {
      if (!args.has('--keep') && fs.existsSync(DATA)) fs.rmSync(DATA, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
    } catch (e) {
      log(`could not delete ${DATA}: ${e.message}`);
    }
  }
  const failed = results.filter((r) => !r.ok);
  log(`${results.length - failed.length}/${results.length} passed; screenshots and report.json in ${OUT}`);
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => {
  console.error('[e2e]', e.message);
  process.exitCode = 1;
});
