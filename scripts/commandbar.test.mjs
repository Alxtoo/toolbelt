// node --test scripts/ : the flyout's search bar (src/lib/commandbar.ts, FL-3).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { MIN_CHARS, TOOLS, matchTools, newest, ownKey, preselected, repick, rowsFor, selected, shown, timerText } from '../src/lib/commandbar.ts';
import { icons } from '../src/lib/icons.ts';
import { clock } from '../src/modules/timers/types.ts';

const all = () => true;
const ids = (q, on = all) => matchTools(q, on).map((t) => t.tool.id + (t.exact ? '!' : ''));
const none = { snippets: [], notes: [] };
const clip = (id) => ({ id, kind: 'text', text: `clip ${id}`, pinned: false, created_at: 0, collections: [], found: null });
const timer = { kind: 'timer', length: '25 min', at: null, days: 0, label: 'thé' };
const found = { snippets: [{ id: 1, name: 's', preview: '' }], notes: [{ id: null, title: 'Scratchpad', excerpt: '' }, { id: 4, title: 'n', excerpt: '' }] };
const conv = { key: 'conv', kind: 'conv', conv: { display: '1', copy: '1' } };
const rows = (q, o = {}) => [...(o.conv ? [conv] : []), ...rowsFor(q, o.timer ?? null, matchTools(q, all), o.found ?? none, o.clips ?? [])];
const at = (r) => r[preselected(r)]?.key;

test('tools match from 2 characters, at the start of a word, any case and accent', () => {
  assert.equal(MIN_CHARS, 2);
  assert.deepEqual([ids(''), ids('o'), ids(' o ')], [[], [], []]);
  assert.deepEqual(ids('OCR'), ['ocr!']);
  assert.deepEqual(ids('scr'), ['ocr', 'scratch']);
  assert.deepEqual(ids('wake'), [], 'not inside a word');
  assert.deepEqual(ids('keep  AW'), ['awake']);
  assert.deepEqual(ids('reglages'), ['settings!']);
  assert.deepEqual(ids('RÉGL'), ['settings']);
  assert.deepEqual(ids('veille'), ['awake!']);
  assert.deepEqual(ids('minut'), ['timers']);
  assert.deepEqual(ids('papiers'), ['clipboard']);
  assert.deepEqual(ids('couleurs'), ['colors!']);
  assert.deepEqual(ids('couleur'), ['pick!', 'colors']);
  assert.deepEqual(ids('colors'), ['colors!']);
  assert.deepEqual(ids('.*'), []);
});

test('at most 3 tools, exact names first, only the modules that are on', () => {
  assert.equal(ids('co').length, 3);
  assert.deepEqual(ids('convert'), ['convert!']);
  assert.deepEqual(ids('couleur', (m) => m !== 'colors'), []);
  assert.deepEqual(ids('settings', () => false), ['settings!']);
  // Every name and alias finds its own tool, alone on that name.
  for (const t of TOOLS) for (const n of [t.name, ...t.also]) assert.deepEqual(ids(n).filter((x) => x.endsWith('!')), [`${t.id}!`], n);
});

test('pages keep the names and icons of the main window', () => {
  const src = readFileSync(new URL('../src/modules.ts', import.meta.url), 'utf8');
  const pages = [...src.matchAll(/id: '(\w+)', name: '([^']+)', icon: '([^']+)', Page/g)].map((m) => m.slice(1, 4));
  assert.equal(pages.length, 7);
  for (const [id, name, icon] of pages) assert.deepEqual(TOOLS.filter((t) => t.page && t.id === id).map((t) => [t.name, t.icon, t.module]), [[name, icon, id]]);
  for (const t of TOOLS) assert.ok(t.icon in icons, t.icon);
});

test('order of the groups', () => {
  const r = rows('scr', { conv: true, timer, found, clips: [clip(1), clip(2)] });
  assert.deepEqual(r.map((x) => x.key), ['conv', 'timer', 'tool:ocr', 'tool:scratch', 'snippet:1', 'note:scratchpad', 'note:4', 'clip:1', 'clip:2']);
  assert.deepEqual(rows('', { clips: [clip(1)] }).map((x) => x.key), ['clip:1'], 'an empty box: the clips only');
});

test('Enter keeps pasting the first clip, except for a conversion, a timer or a tool named exactly', () => {
  const clips = [clip(7), clip(8)];
  assert.equal(at(rows('', { clips })), 'clip:7');
  assert.equal(at(rows('sett', { found, clips })), 'clip:7');
  assert.equal(at(rows('settings', { found, clips })), 'tool:settings');
  assert.equal(at(rows('25m', { timer, clips })), 'timer');
  assert.equal(at(rows('14:30 paris to tokyo', { conv: true, timer, clips })), 'conv');
  assert.equal(at(rows('sett', { found })), 'tool:settings', 'no clip: the first row');
  assert.equal(at(rows('zz', { found })), 'snippet:1');
  assert.equal(preselected([]), 0);
});

test('a reload never moves a selection the user moved', () => {
  const before = rows('', { clips: [clip(3), clip(2), clip(1)] });
  const after = rows('', { clips: [clip(4), clip(3), clip(2), clip(1)] });
  assert.equal(after[selected(after, repick(before, after, 'clip:2', false))].key, 'clip:2');
  assert.equal(after[selected(after, repick(before, after, null, false))].key, 'clip:4', 'not moved: the first clip, as before');
  // A deleted row: the next one takes its place, the last one falls back on the one above; nothing left: nothing picked.
  const cut = rows('', { clips: [clip(3), clip(1)] });
  assert.equal(repick(before, cut, 'clip:2', false), 'clip:1');
  assert.equal(repick(cut, rows('', { clips: [clip(3)] }), 'clip:1', false), 'clip:3');
  assert.equal(repick(cut, [], 'clip:1', false), null);
  // Rows appearing above don't shift it either.
  const more = [conv, ...rows('x', { timer, clips: [clip(3), clip(2)] })];
  assert.equal(more[selected(more, 'clip:2')].key, 'clip:2');
});

test('the picked clip stays, however many copies push it down; only a deleted one gives its place away', () => {
  const clips = (from, to) => Array.from({ length: from - to + 1 }, (_, i) => clip(from - i));
  let [before, picked] = [shown(rows('', { clips: clips(150, 1) }), null), 'clip:51'];
  assert.deepEqual([before.length, before[99].key], [100, 'clip:51']);
  for (const last of [151, 152, 180]) { // new copies
    const after = shown(rows('', { clips: clips(last, 1) }), picked);
    picked = repick(before, after, picked, false);
    assert.equal(after[selected(after, picked)].key, 'clip:51');
    assert.equal(after.length, 101);
    before = after;
  }
  const gone = shown(rows('', { clips: clips(180, 1).filter((c) => c.id !== 51) }), picked);
  assert.deepEqual([gone.length, repick(before, gone, picked, false)], [100, 'clip:81'], 'deleted: the nearest one');
  assert.equal(shown(rows('x', { timer, found, clips: clips(150, 1) }), null).length, 104, 'the other rows are not counted');
});

test('the first answer of a new search selects its preselected row, whatever was clicked on the old rows', () => {
  const before = rows('a', { clips: [clip(1), clip(2)] });
  for (const after of [rows('b', { clips: [clip(5), clip(6)] }), rows('b', { clips: [clip(5), clip(2)] })]) {
    assert.equal(after[selected(after, repick(before, after, 'clip:2', true))].key, 'clip:5');
  }
});

test('a button owns Enter and Space only, a field and the edit sheet every key, the search box none', () => {
  /** An element inside those: `closest` over a list of plain selectors. */
  const el = (...is) => ({ closest: (list) => list.split(', ').some((s) => is.includes(s)) || null });
  const owned = (t) => ['Enter', ' ', 'ArrowDown', 'ArrowUp', 'Delete', 'p', 'Escape'].filter((k) => ownKey(t, k));
  for (const s of ['button', 'a[href]', 'summary']) assert.deepEqual(owned(el(s)), ['Enter', ' '], s);
  for (const s of ['input:not(.search)', 'select', 'textarea', '[contenteditable]', '.sheet']) {
    assert.equal(owned(el(s)).length, 7, s);
    assert.equal(owned(el('button', s)).length, 7, `a button in ${s}`);
  }
  // The search box, a row of the list, the body; the window and the document have no `closest`.
  for (const t of [el(), {}, null]) assert.deepEqual(owned(t), []);
});

test('timer rows', () => {
  const t = (m) => clock(new Date(2026, 0, 1, 0, m).getTime());
  assert.equal(timerText(timer), '25 min · thé');
  assert.equal(timerText({ kind: 'alarm', length: null, at: 870, days: 0, label: '' }), t(870));
  assert.equal(timerText({ kind: 'alarm', length: null, at: 0, days: 0, label: 'x' }), `${t(0)} · x`, 'midnight');
  assert.equal(timerText({ kind: 'alarm', length: null, at: 450, days: 31, label: 'réveil' }), `${t(450)} · Weekdays · réveil`);
});

test('typing never queues: one request runs, only the newest waits', async () => {
  const one = newest();
  const started = [], answered = [], reply = {};
  const ask = (n) => one(() => (started.push(n), new Promise((ok, no) => (reply[n] = { ok, no })))).then(() => answered.push(n), () => answered.push(`${n} failed`));
  const flush = () => new Promise((r) => setTimeout(r, 0));
  for (const n of ['a', 'ab', 'abc', 'abcd']) ask(n);
  assert.deepEqual(started, ['a']);
  reply.a.no(new Error('busy'));
  await flush();
  assert.deepEqual([started, answered], [['a', 'abcd'], ['a failed']], 'a failure does not block the next');
  reply.abcd.ok();
  await flush();
  ask('new');
  assert.deepEqual([started, answered], [['a', 'abcd', 'new'], ['a failed', 'abcd']]);
});
