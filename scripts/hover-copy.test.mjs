// node --test scripts/ : hover = copy in the recent copies menu (src/modules/clipboard/hoverCopy.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { hoverCopy, pointer } from '../src/modules/clipboard/hoverCopy.ts';

/** A controllable clock and copies that finish only when told to. */
function setup(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const started = [], done = [], finish = [];
  let picked = 0;
  const h = hoverCopy((id) => (started.push(id), new Promise((ok, no) => finish.push({ ok, no }))), {
    done: (id, error) => done.push([id, error]),
    picked: () => picked++,
  });
  const flush = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };
  return {
    h, started, done,
    picked: () => picked,
    wait: (ms) => t.mock.timers.tick(ms),
    end: async (error) => { const f = finish.shift(); error ? f.no(error) : f.ok(); await flush(); },
  };
}

test('only a row the pointer rests on is copied', async (t) => {
  const s = setup(t);
  s.h.enter(1);
  s.wait(100);
  s.h.enter(2);
  s.wait(100);
  s.h.leave();
  s.wait(500);
  assert.deepEqual(s.started, [], 'rows crossed or left before their delay');
  s.h.enter(3);
  s.wait(60);
  s.h.enter(3); // moving within the row
  s.wait(60);
  assert.deepEqual(s.started, [3]);
  assert.deepEqual(s.done, [], 'not confirmed yet');
  await s.end();
  assert.deepEqual(s.done, [[3, null]]);
  s.h.leave();
  s.h.enter(3);
  s.wait(120);
  assert.deepEqual(s.started, [3, 3], 'coming back copies again');
});

test('one copy at a time, the last row wins', async (t) => {
  const s = setup(t);
  for (const id of [1, 2, 3]) (s.h.enter(id), s.wait(120));
  assert.deepEqual(s.started, [1], 'the others wait for the slow one');
  await s.end();
  assert.deepEqual(s.started, [1, 3], 'the one in between is dropped');
  await s.end();
  assert.deepEqual(s.done, [[1, null], [3, null]]);
});

test('back on the row being copied: nothing lands after it', async (t) => {
  const s = setup(t);
  for (const id of [1, 2, 1]) (s.h.enter(id), s.wait(120));
  await s.end();
  assert.deepEqual(s.started, [1]);
});

test('a failure is reported and does not stop later copies', async (t) => {
  const s = setup(t);
  s.h.enter(1);
  s.wait(120);
  await s.end('clipboard is busy');
  s.h.enter(2);
  s.wait(120);
  await s.end();
  assert.deepEqual(s.done, [[1, 'clipboard is busy'], [2, null]]);
});

test('a click copies at once, wins over later hovers, and closes only when it worked', async (t) => {
  const s = setup(t);
  s.h.enter(1);
  s.h.click(1);
  assert.deepEqual(s.started, [1], 'no delay');
  s.h.enter(2);
  s.wait(500);
  await s.end('nope');
  assert.equal(s.picked(), 0, 'a failed click leaves the menu open');
  s.h.enter(3);
  s.wait(120);
  s.h.click(3); // while its hover copy runs: not copied twice
  await s.end();
  assert.deepEqual(s.started, [1, 3]);
  assert.equal(s.picked(), 1);
});

test('closing drops a row still waiting for its delay, not one that rested', async (t) => {
  const s = setup(t);
  s.h.click(1);
  s.h.reset();
  s.h.enter(2);
  s.wait(120);
  s.h.enter(3);
  s.h.reset();
  s.wait(500);
  await s.end();
  await s.end();
  assert.deepEqual(s.started, [1, 2]);
  assert.equal(s.picked(), 0, 'an earlier opening\'s click never closes a newer menu');
});

test('a row that opened under the pointer waits for a real movement; any other counts at once', () => {
  const at = (screenX, screenY) => ({ screenX, screenY });
  const usual = pointer(false);
  assert.equal(usual(at(5, 5)), true, 'already resting on a row when the list arrives');
  const still = pointer(true);
  for (let i = 0; i < 3; i++) assert.equal(still(at(5, 5)), false, 'the page noticing it is not a movement');
  assert.equal(still(at(5, 6)), true);
  assert.equal(still(at(5, 5)), true, 'back where it was: it has moved');
});
