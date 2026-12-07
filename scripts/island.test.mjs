// node --test scripts/ : the flyout island's priority (src/lib/island.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { pick } from '../src/lib/island.ts';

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

test('stale or idle things are skipped', () => {
  assert.equal(pick([], [{ ...code, code: '' }], null, now), null, 'wiped code');
  assert.equal(pick([], [{ ...code, at: now - 11 * 60_000 }], null, now), null, 'expired code');
  assert.equal(pick([timer(1, 'paused', now + 5_000)], [], null, now), null, 'paused timer');
  assert.equal(pick([], [], { ...song, playing: false }, now), null, 'paused track');
  assert.equal(pick([], [], { ...song, title: '' }, now).short, 'YTM', 'no title: the app');
});
