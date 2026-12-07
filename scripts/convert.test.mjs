// node --test scripts/ : the unit / time-zone converter (src/modules/convert/convert.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { applySuggestion, convert, convertProblem, fmt, looksLikeConversion, nextPlaceholder, suggest, unitTable, usage, zoneAliasTable } from '../src/modules/convert/convert.ts';
import { recorder, sameDraft } from '../src/modules/convert/history.ts';

const d = (q, now) => convert(q, now)?.display ?? null;

test('units: grammar, aliases, plurals, case', () => {
  assert.equal(d('10 km to mi'), '6.21 mi');
  assert.equal(d('10 KM IN MILES'), '6.21 mi');
  assert.equal(d('5.5 kg to lb'), '12.13 lb');
  assert.equal(d('90 min to h'), '1.5 h');
  assert.equal(d('2 hours in minutes'), '120 min');
  assert.equal(d('10 in to cm'), '25.4 cm'); // "in" as a unit before the "to" keyword
  assert.equal(d('3 feet in m'), '0.914 m');
  assert.equal(d('100 km/h to mph'), '62.14 mph');
  assert.equal(d('1 acre to m2'), '4046.86 m²');
  assert.equal(d('2 cups to ml'), '473.18 ml');
  assert.equal(d('1,000 m to km'), '1 km');
  assert.equal(d('2 sq in to cm2'), '12.9 cm²'); // a unit containing a keyword
  assert.deepEqual(convert('10 km to mi'), { display: '6.21 mi', copy: '6.21 mi' });
});

test('temperature uses offsets, not factors', () => {
  assert.equal(d('72f in c'), '22.22 °C');
  assert.equal(d('-40 c to f'), '-40 °F');
  assert.equal(d('0 °C to K'), '273.15 K');
  assert.equal(d('100 celsius to fahrenheit'), '212 °F');
});

test('data: decimal vs binary prefixes', () => {
  assert.equal(d('1.5 GB to MB'), '1500 MB');
  assert.equal(d('1 GiB to MB'), '1073.74 MB');
  assert.equal(d('1 GB to GiB'), '0.931 GiB');
  assert.equal(d('1024 KiB to MiB'), '1 MiB');
  assert.equal(d('100 mbit to MB'), '12.5 MB');
});

test('formatting has no float noise', () => {
  assert.equal(fmt(0.1 + 0.2), '0.3');
  assert.equal(fmt(6.2137119999), '6.21');
  assert.equal(fmt(-0.0001), '-0.0001');
  assert.equal(fmt(1e20), '1e+20');
  assert.equal(fmt(-0), '0');
});

test('time zones, DST-aware', () => {
  // 20 March 2026: the US is already on summer time (8 Mar), Europe not yet (29 Mar): Paris-New York is 5 h.
  const march = Date.UTC(2026, 2, 20, 10);
  assert.equal(d('14:30 paris to new york', march), '09:30 New York');
  // 1 July 2026: both on summer time again: 6 h.
  const july = Date.UTC(2026, 6, 1, 10);
  assert.equal(d('14:30 paris to new york', july), '08:30 New York');
  assert.equal(d('9am new york in london', july), '14:00 London');
  assert.equal(d('9am london to tokyo', july), '17:00 Tokyo');
  assert.equal(d('9am london to tokyo', Date.UTC(2026, 0, 15, 10)), '18:00 Tokyo');
  assert.equal(d('11pm UTC to tokyo', july), '08:00 Tokyo (next day)');
  assert.equal(d('1:00 tokyo to la', july), '09:00 LA (previous day)');
  assert.equal(d('12:00 CET to PST', july), '03:00 PST'); // CET is DST-aware (Paris)
  assert.equal(d('12:00 utc+5:30 to utc', july), '06:30 UTC');
  assert.equal(d('12:00 Europe/Berlin to America/Sao_Paulo', july), '07:00 Sao Paulo');
  assert.deepEqual(convert('14:30 paris to tokyo', july), { display: '21:30 Tokyo', copy: '21:30' });
  assert.match(d('now in tokyo'), /^\d{2}:\d{2} Tokyo/);
  assert.match(d('time in utc'), /^\d{2}:\d{2} UTC/);
});

test('rejects junk', () => {
  for (const q of ['', 'hello', 'hello world to there', '10 km to kg', '10 foo to bar', 'km to mi', '25:00 paris to tokyo',
    '13pm paris to tokyo', '10 paris to tokyo', '14:30 atlantis to tokyo', 'now in nowhere', '12:00 utc+20 to utc', 'https://x.com/a to b']) {
    assert.equal(convert(q), null, q);
  }
});

test('reference panel lists only what parses', () => {
  const t = unitTable();
  assert.equal(t.length, 8);
  for (const cat of t) {
    assert.ok(cat.units.length > 1, cat.name);
    const base = cat.units[0].sym;
    for (const u of cat.units) {
      for (const a of [u.sym, ...u.aliases]) {
        const r = convert(`1 ${a} to ${u.sym}`);
        assert.ok(r && r.display.endsWith(` ${u.sym}`), `${cat.name}: "${a}" -> ${r?.display}`);
        assert.ok(convert(`1 ${a} to ${base}`), `${a} to ${base}`);
      }
    }
    // the panel's clickable example
    assert.ok(convert(`1 ${cat.units.at(-1).sym} to ${base}`), cat.name);
  }
  const july = Date.UTC(2026, 6, 1, 10);
  for (const z of zoneAliasTable()) for (const a of z.aliases) assert.ok(convert(`12:00 utc to ${a}`, july), a);
});

// Suggestions at the end of `text` (or for a selection), as their inserted strings.
const ins = (text, start = text.length, end = start, freq) => suggest(text, start, end, freq).items.map((i) => i.insert);

test('suggestions: units after a number, by commonness', () => {
  const k = ins('10 k');
  assert.deepEqual(k.slice(0, 2), ['km ', 'kg '], 'common first, a space follows a source unit');
  for (const u of ['K ', 'KB ', 'km/h ']) assert.ok(k.includes(u), u); // kelvin, kilobyte, speed
  assert.equal(suggest('10 k', 4).from, 3, 'replaces the typed "k"');
  assert.equal(ins('10 km')[0], 'km ', 'exact match first');
  assert.equal(ins('10 ').length, 8, 'any unit, capped');
  assert.deepEqual(ins('10'), [], 'still typing the number');
  assert.deepEqual(ins('10 xyz'), []);
  assert.equal(ins('10 sq i')[0], 'sq in ', 'multi-word alias');
});

test('suggestions: after to/in only the same dimension', () => {
  const t = suggest('10 km to ', 9).items;
  assert.ok(t.length > 0 && t.every((i) => convert(`10 km to ${i.insert}`)), 'every target converts');
  assert.ok(!t.some((i) => i.insert === 'km'), 'not the source unit');
  assert.ok(ins('10 kg in ').every((u) => convert(`1 kg to ${u}`)));
  assert.ok(ins('10 in to ').includes('cm'), '"in" as a unit, then "to"');
  assert.deepEqual(ins('10 km ').slice(0, 2), ['to m', 'to mi'], 'after a complete source unit: "to <unit>"');
  assert.equal(suggest('10 km t', 7).from, 6, '"t" becomes "to …"');
  assert.deepEqual(ins('10 km to mi'), [], 'complete: no popup, Enter copies');
  assert.deepEqual(ins('72 f to c'), []);
});

test('suggestions: cities around a time, templates when empty', () => {
  assert.ok(ins('14:30 pa').includes('Paris '));
  assert.ok(ins('14:30 paris to to').some((s) => s === 'Tokyo'), 'target city, no trailing space');
  assert.ok(ins('9am new y').includes('New York '));
  assert.ok(ins('now in ').includes('Tokyo'));
  assert.ok(ins('now ')[0].startsWith('in '), '"now " -> "in <city>"');
  assert.ok(ins('14:30 paris ')[0].startsWith('to '));
  assert.deepEqual(ins('now in tokyo'), []);
  assert.deepEqual(ins(''), ['<n> <unit> to <unit>', '<time> <city> to <city>', 'now in <city>']);
  assert.deepEqual(ins('no'), ['now in <city>']);
  assert.deepEqual(ins('ti'), ['time in <city>']);
  assert.deepEqual(ins('hello'), []);
});

test('suggestions: history frequency ranks up, templates fill placeholders', () => {
  const f = usage([{ expr: '10 nmi to kn', uses: 1 }, { expr: '3 knots in mph', uses: 4 }, { expr: '9am paris to lima', uses: 2 }, { expr: 'now in lima', uses: 1 }]);
  assert.equal(f.get('u:kn'), 5);
  assert.equal(f.get('u:nmi'), 1);
  assert.equal(f.get('z:lima'), 3);
  assert.equal(ins('10 k', 4, 4, f)[0], 'kn ', 'used 5 times beats km');
  assert.equal(ins('14:30 l', 7, 7, f)[0], 'Lima ');
  // Template: insert, then each accepted suggestion moves to the next placeholder.
  let s = applySuggestion('', suggest('', 0), '<n> <unit> to <unit>');
  assert.deepEqual(s, { text: '<n> <unit> to <unit>', start: 0, end: 3 });
  let text = '10' + s.text.slice(3); // typed over "<n>"
  const p = nextPlaceholder(text, 2); // Tab
  assert.deepEqual(p, { start: 3, end: 9 });
  const u = suggest(text, p.start, p.end);
  assert.equal(u.items.find((i) => i.label === 'km')?.insert, 'km', 'no extra space before " to"');
  s = applySuggestion(text, u, 'km');
  assert.deepEqual(s, { text: '10 km to <unit>', start: 9, end: 15 });
  const v = suggest(s.text, s.start, s.end);
  assert.ok(v.items.every((i) => convert(`1 km to ${i.insert}`)));
  s = applySuggestion(s.text, v, 'mi');
  assert.deepEqual(s, { text: '10 km to mi', start: 11, end: 11 });
  // A caret inside a word replaces the whole word.
  const w = suggest('10 k to mi', 4);
  assert.equal(applySuggestion('10 k to mi', w, w.items[0].insert).text, '10 km to mi');
  assert.deepEqual(ins('10 km to mi', 0, 5), [], 'a plain selection gets nothing');
});

test('same draft = same first token', () => {
  assert.ok(sameDraft('10 km to m', '10 km to mi'));
  assert.ok(sameDraft('10 km to mi', '10 km to'), 'backspacing');
  assert.ok(!sameDraft('10 km to mi', '10 kg to lb'), 'a different conversion keeps its entry');
  assert.ok(!sameDraft('10 km to mi', '100 km to mi'));
  assert.ok(!sameDraft('', ''));
});

test('flyout: only text that starts like a conversion gets suggestions', () => {
  for (const q of ['10', '10 k', ' 2.5 kg to', '-4 c', '.5 mi', '14:30 par', '9am', 'now', 'now in tok', 'NOW '])
    assert.ok(looksLikeConversion(q), q);
  for (const q of ['', 'invoice', 'no', 'nowhere', 'know 10', 'km 10', '#10', 'time in tokyo'])
    assert.ok(!looksLikeConversion(q), q);
});

test('history recorder: CV-4 rules shared by the page and the flyout', async () => {
  const calls = [];
  let id = 0;
  const rec = recorder(async (a) => (calls.push(a), { id: ++id, created: true })); // every expression here is new to Rust
  const r = (q) => convert(q, 0);
  // Auto-records of one draft replace each other; the same expression is never auto-recorded twice in a row.
  assert.equal(await rec.record('10 km to m', r('10 km to m'), true), true);
  assert.equal(await rec.record('10 km to mi', r('10 km to mi'), true), true);
  assert.equal(calls[1].replace, 1);
  assert.equal(await rec.record('10 km to mi', r('10 km to mi'), true), false);
  // A copy of the auto-recorded expression keeps that row for good: no second row, and the next draft can't replace it.
  assert.equal(await rec.record('10 km to mi', r('10 km to mi'), false), false);
  // Copying again later is a new run (moves to the top, uses + 1 in Rust).
  assert.equal(await rec.record('10 km to mi', r('10 km to mi'), false), true);
  assert.equal(calls.at(-1).replace, null);
  await rec.record('10 km to mil', r('10 km to mi'), true);
  assert.equal(calls.at(-1).replace, null);
  // A copy from the flyout (fresh recorder): one row with the shown and copied text.
  const fly = recorder(async (a) => (calls.push(a), { id: 99, created: true }));
  assert.equal(await fly.record('72f in c', r('72f in c'), false), true);
  assert.deepEqual(calls.at(-1), { expr: '72f in c', result: r('72f in c').display, copy: r('72f in c').copy, replace: null });
  // Copying again re-runs it (moves to the top in Rust).
  assert.equal(await fly.record('72f in c', r('72f in c'), false), true);
  // forget(): the next record never replaces.
  const n = calls.length;
  await rec.record('5 kg to lb', r('5 kg to lb'), true);
  rec.forget();
  await rec.record('5 kg to lbs', r('5 kg to lb'), true);
  assert.equal(calls[n + 1].replace, null);
});

test('M9: a copy after the auto-record keeps the exact copied result on that row', async () => {
  const calls = [];
  const rec = recorder(async (a) => (calls.push(a), { id: 7, created: calls.length === 1 }));
  const at = (t) => ({ display: `${t} Tokyo`, copy: t });
  assert.equal(await rec.record('now in tokyo', at('10:00'), true), true);
  assert.equal(await rec.record('now in tokyo', at('10:01'), true), false, 'ticks are never auto-recorded');
  assert.equal(await rec.record('now in tokyo', at('10:01'), false), true, 'the copy rewrites the row');
  assert.deepEqual(calls.at(-1), { expr: 'now in tokyo', result: '10:01 Tokyo', copy: '10:01', replace: 7 });
  // A loaded entry copied again is a new run, not a rewrite.
  rec.load({ id: 3, expr: '5 kg to lb', result: '11.02 lb', copy: '11.02 lb' });
  await rec.record('5 kg to lb', convert('5 kg to lb', 0), false);
  assert.equal(calls.at(-1).replace, null);
});

test('M7: skipped and repeated wall times, real day deltas, no prototype zones', () => {
  const spring = Date.UTC(2026, 2, 29, 12); // Paris skips 02:00-03:00
  assert.equal(d('02:30 paris to utc', spring), null);
  assert.match(convertProblem('02:30 paris to utc', spring), /02:30 doesn't exist in Paris/);
  assert.equal(d('03:30 paris to utc', spring), '01:30 UTC');
  assert.equal(d('01:30 paris to utc', spring), '00:30 UTC');
  const fall = Date.UTC(2026, 9, 25, 12); // Paris repeats 02:00-03:00
  assert.deepEqual(convert('02:30 paris to utc', fall), { display: '00:30 or 01:30 UTC (happens twice in Paris today)', copy: '00:30 or 01:30' });
  assert.equal(d('02:30 paris to tokyo', fall), '09:30 or 10:30 Tokyo (happens twice in Paris today)');
  assert.equal(convertProblem('02:30 paris to utc', fall), null);
  const july = Date.UTC(2026, 6, 1, 12);
  assert.equal(d('23:00 utc-12 to utc+14', july), '01:00 UTC+14 (+2 days)');
  assert.equal(d('01:00 utc+14 to utc-12', july), '23:00 UTC-12 (-2 days)');
  assert.equal(d('23:00 utc-12 to utc+13', july), '00:00 UTC+13 (+2 days)');
  assert.equal(d('11pm utc to tokyo', july), '08:00 Tokyo (next day)');
  for (const q of ['now in constructor', 'now in __proto__', '10:00 tostring to paris', 'now in hasownproperty']) {
    assert.doesNotThrow(() => convert(q, july), q);
    assert.equal(d(q, july), null, q);
  }
  assert.equal(convertProblem('10 km to mi'), null);
});
