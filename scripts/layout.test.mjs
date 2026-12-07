// node --test scripts/ : the Overview layout helpers (src/lib/layout.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { available, dropIndex, move, moveBefore, patch, pieceOf } from '../src/lib/layout.ts';

test('move reorders without mutating', () => {
  const a = ['a', 'b', 'c', 'd'];
  assert.deepEqual(move(a, 0, 2), ['b', 'c', 'a', 'd']);
  assert.deepEqual(move(a, 3, 0), ['d', 'a', 'b', 'c']);
  assert.deepEqual(move(a, 1, 9), ['a', 'c', 'd', 'b'], 'clamped to the end');
  assert.deepEqual(move(a, 5, 0), a, 'bad index: unchanged');
  assert.deepEqual(a, ['a', 'b', 'c', 'd']);
});

test('dropIndex follows reading order', () => {
  // Two half cards on row 1, one full card on row 2.
  const rects = [
    { left: 0, top: 0, width: 100, height: 50 },
    { left: 110, top: 0, width: 100, height: 50 },
    { left: 0, top: 60, width: 210, height: 50 },
  ];
  assert.equal(dropIndex(10, 20, rects), 0, 'left half of the first card');
  assert.equal(dropIndex(80, 20, rects), 1, 'right half of the first card: before the second');
  assert.equal(dropIndex(200, 20, rects), 2, 'right half of the second card');
  assert.equal(dropIndex(50, 80, rects), 2, 'left half of the full card');
  assert.equal(dropIndex(50, 200, rects), 3, 'below everything: the end');
});

test('pieces, modules and patches', () => {
  assert.equal(pieceOf('ocr'), 'tools');
  assert.equal(pieceOf('media'), 'media');
  assert.equal(pieceOf('convert'), undefined);
  const on = (m) => m !== 'awake' && m !== 'ocr';
  assert.ok(available({ id: 'tools', width: 'full', shown: true }, on), 'colors still enabled');
  assert.ok(!available({ id: 'tools', width: 'full', shown: true }, (m) => !['awake', 'ocr', 'colors'].includes(m)));
  assert.ok(!available({ id: 'nope', width: 'full', shown: true }, () => true));
  const l = [{ id: 'media', width: 'half', shown: true }, { id: 'mail', width: 'half', shown: true }];
  assert.deepEqual(patch(l, 'mail', { shown: false })[1], { id: 'mail', width: 'half', shown: false });
  assert.equal(l[1].shown, true);
});

test('moveBefore places an item before another, or at the end', () => {
  const l = ['a', 'b', 'c', 'd'].map((id) => ({ id }));
  const ids = (x) => x.map((i) => i.id).join('');
  assert.equal(ids(moveBefore(l, 'a', 'c')), 'bacd');
  assert.equal(ids(moveBefore(l, 'd', 'a')), 'dabc');
  assert.equal(ids(moveBefore(l, 'b', null)), 'acdb');
  assert.equal(ids(moveBefore(l, 'b', 'b')), 'abcd');
  assert.equal(ids(moveBefore(l, 'x', 'a')), 'abcd', 'unknown id: unchanged');
  assert.equal(ids(moveBefore(l, 'a', 'x')), 'bcda', 'unknown target: the end');
});
