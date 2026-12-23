// node --test scripts/ : the flyout island's priority (src/lib/island.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { GLOW_LEVELS, GLOW_MAX, ISLAND_STYLES, MUTED, NIGHT, SHEEN, VEIL, glows, hues, luminance, pick, scene } from '../src/lib/island.ts';
import { left, urgent } from '../src/modules/timers/types.ts';

const now = 1_000_000_000;
const timer = (id, state, due_at, label = '') => ({ id, label, due_at, kind: 'timer', created_at: 0, state, left_ms: null });
const song = { id: 'ytm', title: 'Song', artist: 'Band', album: '', app: 'YTM', playing: true, timeline: null };
const code = { code: '123456', sender: 'GitHub', at: now - 5_000 };

test('priority: alarm > code > timer > media', () => {
  const t = [timer(1, 'active', now + 65_000, 'tea'), timer(2, 'active', now + 30_000)];
  assert.equal(pick([...t, timer(3, 'fired', now - 1, 'oven')], [code], song, now).long, 'oven · done');
  assert.equal(pick(t, [code], song, now).long, 'Code · GitHub');
  const tm = pick(t, [], song, now);
  assert.deepEqual([tm.kind, tm.key, tm.short, tm.long], ['timer', 'timer:2', '0:30', 'Timer · 0:30'], 'soonest running timer');
  assert.equal(pick([], [], song, now).long, 'Song — Band');
  assert.equal(pick([], [], null, now), null);
});

test('a repeating alarm shows in its last hour only', () => {
  const daily = { ...timer(1, 'active', now + 3_600_001, 'wake up'), kind: 'alarm', repeat_days: 127, repeat_at: 450 };
  assert.equal(pick([daily], [], song, now).kind, 'media');
  assert.equal(pick([daily], [], null, now), null);
  assert.equal(pick([daily], [], song, now + 1).long, 'wake up · 1:00:00');
  assert.equal(pick([{ ...daily, repeat_days: 0 }], [], song, now).kind, 'timer', 'a one-shot alarm always does');
  assert.equal(pick([{ ...daily, state: 'fired' }], [], song, now).kind, 'alarm');
});

test('stale or idle things are skipped', () => {
  assert.equal(pick([], [{ ...code, code: '' }], null, now), null, 'wiped code');
  assert.equal(pick([], [{ ...code, at: now - 11 * 60_000 }], null, now), null, 'expired code');
  assert.equal(pick([timer(1, 'paused', now + 5_000)], [], null, now), null, 'paused timer');
  assert.equal(pick([], [], { ...song, playing: false }, now), null, 'paused track');
  assert.equal(pick([], [], { ...song, title: '' }, now).short, 'YTM', 'no title: the app');
});

test('duration countdown and priority ignore wall-clock changes', (t) => {
  t.mock.method(performance, 'now', () => 1000);
  const duration = { ...timer(1, 'active', now + 30_000), remaining_ms: 30_000, elapsed_due: performance.now() + 30_000 };
  assert.equal(pick([duration], [], null, now + 3_600_000).short, '0:30');
  assert.equal(pick([duration], [], null, now - 3_600_000).short, '0:30');
  const alarm = { ...timer(2, 'active', now + 10_000), kind: 'alarm' };
  assert.equal(pick([duration, alarm], [], null, now).key, 'timer:2');
  assert.equal(pick([duration, alarm], [], null, now - 3_600_000).key, 'timer:1');
});

test('duration display uses elapsed time; alarms and paused timers keep their semantics', (t) => {
  let elapsed = 1000;
  t.mock.method(performance, 'now', () => elapsed);
  const duration = { ...timer(1, 'active', 70_000), elapsed_due: 71_000 };
  assert.equal(left(duration, 3_600_000), '1:10');
  assert.equal(left(duration, -3_600_000), '1:10');
  assert.equal(urgent(duration, 3_600_000), false);
  elapsed += 15_000;
  assert.equal(left(duration, -3_600_000), '0:55');
  assert.equal(urgent(duration, -3_600_000), true);
  assert.equal(left({ ...duration, state: 'paused', left_ms: 20_000 }, 3_600_000), '0:20');
  assert.equal(left({ ...duration, kind: 'alarm' }, 60_000), '0:10');
});

test('glows: dominant cover colours, dimmed for contrast', () => {
  const px = (...cols) => cols.flatMap(([c, n]) => Array.from({ length: n }, () => [...c, 255]).flat());
  const parse = (s) => s.match(/\d+/g).map(Number);
  const g = glows(px([[230, 40, 40], 60], [[30, 60, 220], 30], [[250, 250, 250], 5], [[0, 0, 0], 50]));
  assert.equal(g.length, 3);
  const [red, blue] = g.map(parse);
  assert.ok(red[0] > red[1] * 3 && red[0] > red[2] * 3, `most of the cover first: ${g[0]}`);
  assert.ok(blue[2] > blue[0] * 2, `then the blue: ${g[1]}`);
  for (const c of [...g, ...NIGHT]) assert.ok(luminance(parse(c)) <= GLOW_MAX + 0.002, `${c} dark enough for white text`);
  assert.deepEqual(glows(px([[0, 0, 0], 20])), NIGHT, 'a black cover: the night palette');
  assert.deepEqual(glows([]), NIGHT, 'no pixels');
});

test('every island style and intensity keeps white and muted text AA over its brightest spot', () => {
  const parse = (s) => s.match(/\d+/g).map(Number);
  // Over a colour: the sheen (white at SHEEN alpha) on top, the worst case at the island's top edge.
  const lit = (c) => c.map((x) => x * (1 - SHEEN) + 255 * SHEEN);
  const contrast = (fg, bg) => (luminance(fg) + 0.05) / (luminance(bg) + 0.05);
  const ok = (bg, what) => {
    assert.ok(contrast(MUTED, lit(bg)) >= 4.5, `${what}: muted ${contrast(MUTED, lit(bg)).toFixed(2)}`);
    assert.ok(contrast([243, 244, 248], lit(bg)) >= 4.5, `${what}: text`);
  };
  for (const level of Object.keys(GLOW_LEVELS)) {
    for (const [id] of ISLAND_STYLES) for (const c of hues(scene(id), level)) ok(parse(c), `${id} ${level} ${c}`);
    // Cover glows: any cover colour, white included, dimmed to the level.
    for (const c of glows([255, 255, 255, 255, 255, 240, 0, 255, 0, 255, 255, 255], GLOW_LEVELS[level])) ok(parse(c), `cover ${level} ${c}`);
    // Blurred cover: a white area of the image under the veil (rgb 8 9 20 at VEIL alpha).
    const a = VEIL[level];
    ok([8, 9, 20].map((v) => 255 * (1 - a) + v * a), `blur ${level}`);
  }
  assert.ok(GLOW_LEVELS.subtle < GLOW_LEVELS.normal && GLOW_LEVELS.normal < GLOW_LEVELS.vivid);
  assert.deepEqual(scene('cover'), 'night', 'the cover styles fall back to Night');
  assert.deepEqual(scene('blur'), 'night');
  assert.equal(GLOW_MAX, GLOW_LEVELS.normal);
  assert.deepEqual(glows([], GLOW_LEVELS.vivid, hues('ocean', 'vivid')), hues('ocean', 'vivid'), 'no cover: the given fallback');
});
