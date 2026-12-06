// node --test scripts/ : the unit / time-zone converter (src/modules/convert/convert.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { convert, fmt, unitTable, zoneAliasTable } from '../src/modules/convert/convert.ts';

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
