// node --test scripts/ : where a delayed image insertion lands (src/modules/scratch/pending.ts, audit M8).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { EditorState } from '@codemirror/state';
import { pending, release, reserve, spanOf } from '../src/modules/scratch/pending.ts';

const start = (doc, span) => {
  const r = reserve(span);
  return { r, s: EditorState.create({ doc, extensions: [pending] }).update({ effects: r.effect }).state };
};

test('the reserved range follows edits made before it', () => {
  const { r, s } = start('hello world', { from: 6, to: 6 });
  const s2 = s.update({ changes: { from: 0, insert: 'oh, ' } }).state;
  assert.deepEqual(spanOf(s2, r.id), { from: 10, to: 10 });
  assert.equal(s2.sliceDoc(10), 'world');
});

test('edits after it leave it alone; text typed at a caret stays after the insertion point', () => {
  const { r, s } = start('ab', { from: 1, to: 1 });
  const s2 = s.update({ changes: { from: 1, insert: 'xyz' } }).state;
  assert.deepEqual(spanOf(s2, r.id), { from: 1, to: 1 });
});

test('a selection still replaced when untouched; collapsed when edited meanwhile', () => {
  const { r, s } = start('keep SELECTED keep', { from: 5, to: 13 });
  const moved = s.update({ changes: { from: 0, insert: '>' } }).state;
  assert.deepEqual(spanOf(moved, r.id), { from: 6, to: 14 });
  assert.equal(moved.sliceDoc(6, 14), 'SELECTED');
  // The user typed over the selection while the image was saving: their text must survive.
  const typed = s.update({ changes: { from: 5, to: 13, insert: 'new text' } }).state;
  const span = spanOf(typed, r.id);
  assert.equal(span.from, span.to);
  assert.equal(typed.sliceDoc(span.from, span.to), '');
  assert.equal(span.from, 5);
});

test('the range survives deletion of everything around it', () => {
  const { r, s } = start('0123456789', { from: 4, to: 4 });
  const s2 = s.update({ changes: { from: 0, to: 10 } }).state;
  assert.deepEqual(spanOf(s2, r.id), { from: 0, to: 0 });
});

test('released or replaced state: no range', () => {
  const { r, s } = start('x', { from: 0, to: 1 });
  assert.equal(spanOf(s.update({ effects: release(r.id) }).state, r.id), undefined);
  // Another note opened (setState with a fresh state).
  assert.equal(spanOf(EditorState.create({ doc: 'other', extensions: [pending] }), r.id), undefined);
});
