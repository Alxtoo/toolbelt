// node --test scripts/ : writing and deleting snippets (src/modules/clipboard/snippets.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { drafts, twoStep } from '../src/modules/clipboard/snippets.ts';

function setup() {
  const s = { draft: null };
  const view = () => drafts(() => s.draft, (d) => (s.draft = d));
  return { s, view, w: view() };
}
const later = () => Promise.withResolvers();

test('one save at a time, even from a view opened again meanwhile', async () => {
  const { s, view, w } = setup();
  w.open({ id: null, name: 'a', text: 'b' });
  const reply = later();
  const written = [];
  const write = (d) => (written.push(d.name), reply.promise);
  const first = w.save(write);
  assert.equal(s.draft.saving, true, 'the form is locked');
  assert.equal(await w.save(write), null);
  assert.equal(await view().save(write), null);
  reply.resolve(7);
  assert.equal(await first, 7);
  assert.deepEqual(written, ['a']);
  assert.equal(s.draft, null);
  assert.equal(await w.save(write), null, 'nothing left to save');
});

test('a failed save keeps the draft, unlocked', async () => {
  const { s, w } = setup();
  w.open({ id: 3, name: 'a', text: 'long text' });
  await assert.rejects(w.save(() => Promise.reject(new Error('no key'))), /no key/);
  assert.deepEqual([s.draft.text, s.draft.saving], ['long text', false]);
  assert.equal(await w.save(async () => 3), 3);
});

test('a save closes only its own draft', async () => {
  const { s, w } = setup();
  w.open({ id: null, name: 'a', text: 'a' });
  const reply = later();
  const saved = w.save(() => reply.promise);
  const other = { id: null, name: 'b', text: 'b' };
  w.open(other);
  reply.resolve(1);
  await saved;
  assert.equal(s.draft, other);
});

test('a late text never replaces a draft opened meanwhile', async () => {
  const { s, w } = setup();
  const [a, b] = [later(), later()];
  const slow = w.edit(1, 'one', () => a.promise);
  w.open({ id: null, name: '', text: '' });
  s.draft.text = 'typed';
  a.resolve('old');
  await slow;
  assert.equal(s.draft.text, 'typed');

  w.open(null);
  const direct = w.edit(1, 'one', () => b.promise);
  s.draft = { id: null, name: 'from a clip', text: 'x' }; // "Save as snippet" sets it from the page
  b.resolve('old');
  await direct;
  assert.equal(s.draft.name, 'from a clip');

  s.draft = null;
  const [c, d] = [later(), later()];
  const both = [w.edit(1, 'one', () => c.promise), w.edit(2, 'two', () => d.promise)];
  d.resolve('2');
  c.resolve('1');
  await Promise.all(both);
  assert.deepEqual(s.draft, { id: 2, name: 'two', text: '2' }, 'the last one asked for');

  s.draft = null;
  const e = later();
  const failing = w.edit(1, 'one', () => e.promise);
  w.open({ id: null, name: '', text: '' });
  e.reject(new Error('late'));
  await failing; // not this draft's error
  w.open(null);
  await assert.rejects(w.edit(1, 'one', () => Promise.reject(new Error('unreadable'))), /unreadable/);
});

test('deleting takes two distinct presses on the same item', (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let armed = null;
  const d = twoStep((id) => (armed = id));
  assert.equal(d.press(1, true), false);
  assert.equal(armed, null, 'a held key does not arm');
  assert.equal(d.press(1), false);
  for (let i = 0; i < 30; i++) assert.equal(d.press(1, true), false, 'nor confirm');
  assert.equal(armed, 1);
  assert.equal(d.press(1), true);
  assert.equal(armed, null);
  // Another item, or leaving and coming back, starts over.
  d.press(1);
  assert.equal(d.press(2), false);
  d.cancel();
  assert.equal(d.press(2), false);
  t.mock.timers.tick(3000);
  assert.equal(armed, null, 'forgotten after a while');
  assert.equal(d.press(2), false);
  t.mock.timers.tick(2000);
  d.cancel();
  d.press(2);
  t.mock.timers.tick(2000);
  assert.equal(armed, 2, 'an earlier wait does not cut this one short');
});
