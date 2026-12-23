// node --test scripts/ : the scratchpad never saves over text it didn't read (src/modules/scratch/draft.ts, SP-1).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { draft, forget } from '../src/modules/scratch/draft.ts';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let ids = 0;
/** A database and an editor; `answers` are the pending reads, answered by hand. */
function setup() {
  const id = ++ids; // a note of its own: what isn't saved is shared by the editors of a note
  const s = { broken: false, db: 'old text', value: '', error: '', firsts: 0, typing: false, answers: [] };
  s.pad = draft(
    {
      id,
      read: () => new Promise((ok, fail) => s.answers.push({ ok: (t = s.db) => ok(t), fail })),
      write: async (t) => {
        if (s.broken) throw 'busy';
        s.db = t;
      },
      show: (t, first) => ((s.value = t), (s.firsts += first)),
      error: (m) => (s.error = m),
      typing: () => s.typing,
    },
    10,
  );
  return s;
}

test('typing before the first read answered saves nothing', async () => {
  const s = setup();
  s.pad.load();
  s.pad.edit('x');
  s.answers[0].ok();
  await sleep(30);
  assert.equal(s.db, 'old text');
  assert.equal(s.value, 'old text');
  s.pad.edit('old text, more');
  await sleep(30);
  assert.equal(s.db, 'old text, more');
});

test('a failed read stays locked with its error until a retry works', async () => {
  const s = setup();
  s.pad.load();
  s.answers[0].fail('disk error');
  await sleep(0);
  assert.equal(s.error, 'disk error');
  s.pad.edit('x');
  await sleep(30);
  assert.deepEqual([s.db, s.firsts], ['old text', 0]);
  s.pad.load();
  s.answers[1].ok();
  await sleep(0);
  assert.deepEqual([s.value, s.error, s.firsts], ['old text', '', 1]);
});

test('an update from the other surface: never over typed text, and only the latest answer', async () => {
  const s = setup();
  s.pad.load();
  s.pad.load(); // changed elsewhere meanwhile
  s.answers[1].ok('newer');
  await sleep(0);
  s.answers[0].ok('older');
  await sleep(0);
  assert.deepEqual([s.value, s.firsts], ['newer', 1]);
  s.pad.load();
  s.pad.edit('typed');
  s.answers[2].ok('from elsewhere');
  await sleep(0);
  assert.equal(s.value, 'newer', 'a pending edit wins');
  await sleep(30);
  assert.equal(s.db, 'typed');
  s.typing = true;
  s.pad.load();
  s.answers[3].ok('from elsewhere');
  await sleep(0);
  assert.equal(s.value, 'newer', 'so does the caret being there');
});

test('save() before switching notes: tells when the text could not be saved, and tries it again', async () => {
  const s = setup();
  assert.equal(await s.pad.save(), true, 'nothing typed');
  s.pad.load();
  s.answers[0].ok();
  await sleep(0);
  s.broken = true;
  s.pad.edit('typed');
  assert.deepEqual([await s.pad.save(), s.error], [false, 'busy']);
  assert.equal(await s.pad.save(), false, 'still not saved');
  s.pad.load();
  s.answers[1].ok('from elsewhere');
  await sleep(0);
  assert.equal(s.value, 'old text', 'nothing replaces a text that is only here');
  s.broken = false;
  assert.deepEqual([await s.pad.save(), s.db, s.error], [true, 'typed', '']);
  s.pad.edit('more');
  const first = s.pad.save();
  assert.equal(s.pad.save(), first, 'a save on its way is waited for, not repeated');
  assert.equal(await first, true);
});

test('closing flushes a pending edit, and saves nothing when nothing was read', async () => {
  const s = setup();
  s.pad.load();
  s.answers[0].ok();
  await sleep(0);
  s.pad.edit('last words');
  await s.pad.close();
  assert.equal(s.db, 'last words');
  const t = setup();
  t.pad.load();
  t.pad.edit('x');
  await t.pad.close();
  t.answers[0].ok();
  await sleep(30);
  assert.deepEqual([t.db, t.value], ['old text', '']);
});

/** Notes in a database whose writes are answered by hand (`writes`), and editors opened on them. */
function book() {
  const b = { db: {}, writes: [] };
  b.open = (id, wait = 10_000) => {
    const e = { value: null, error: '', typing: false };
    e.pad = draft(
      {
        id,
        read: async () => b.db[id] ?? '',
        write: (text) => new Promise((ok, no) => b.writes.push({ id, text, ok: () => ((b.db[id] = text), ok()), no })),
        show: (t) => (e.value = t),
        error: (m) => (e.error = m),
        typing: () => e.typing,
      },
      wait,
    );
    return e;
  };
  return b;
}

test('save() goes on until the latest text is saved, one write after another', async () => {
  const b = book();
  const e = b.open(++ids);
  await e.pad.load();
  e.pad.edit('one');
  const left = e.pad.save(); // go to another note
  e.pad.edit('one two'); // typed while it is on its way
  assert.equal(b.writes.length, 1);
  let answer;
  left.then((v) => (answer = v));
  b.writes[0].ok();
  await sleep(0);
  assert.deepEqual([answer, b.writes.length, b.writes[1]?.text], [undefined, 2, 'one two'], 'not saved yet');
  e.pad.edit('one two three');
  b.writes[1].no('busy'); // an outdated text: what counts is the one after it
  await sleep(0);
  b.writes[2].no('too long');
  assert.equal(await left, false, 'the latest one was refused: stay');
  assert.deepEqual([b.writes.length, e.error], [3, 'too long']);
  const again = e.pad.save();
  b.writes[3].ok();
  assert.deepEqual([await again, b.db[ids], e.error], [true, 'one two three', '']);
});

test('a refused text outlives its editor: the next one shows it with its error, and saves it', async () => {
  const b = book();
  const [a, other] = [++ids, ++ids];
  Object.assign(b.db, { [a]: 'old A', [other]: 'old B' });
  const first = b.open(a);
  await first.pad.load();
  first.pad.edit('typed');
  first.pad.close(); // another page
  const early = b.open(a); // back before the answer
  await early.pad.load();
  assert.deepEqual([early.value, early.error], ['typed', '']);
  b.writes[0].no('too long');
  await sleep(0);
  assert.equal(early.error, 'too long', 'the failure is told where the text is now');
  early.pad.close(); // tries again
  b.writes[1].no('too long');
  await sleep(0);

  const b2 = b.open(other);
  await b2.pad.load();
  assert.deepEqual([b2.value, b2.error], ['old B', ''], 'never in another note');
  b2.pad.close();

  const back = b.open(a);
  await back.pad.load();
  assert.deepEqual([back.value, back.error], ['typed', 'too long']);
  b.db[a] = 'from the other window';
  await back.pad.load();
  assert.equal(back.value, 'typed', 'an update does not replace it');
  back.pad.edit('shorter');
  const saved = back.pad.save();
  b.writes[2].ok();
  assert.deepEqual([await saved, b.writes[2].text, back.error], [true, 'shorter', '']);
  back.pad.close();
  b.db[a] = 'changed since';
  const later = b.open(a);
  await later.pad.load();
  assert.equal(later.value, 'changed since', 'forgotten once saved');
});

test('a deleted note takes its unsaved text along: a new note can get its id', async () => {
  const b = book();
  const id = ++ids;
  const e = b.open(id);
  await e.pad.load();
  e.pad.edit('typed');
  e.pad.close();
  forget(id);
  b.writes[0].no('That note is gone'); // answered after the deletion
  await sleep(0);
  b.db[id] = 'a new note';
  const next = b.open(id);
  await next.pad.load();
  assert.deepEqual([next.value, next.error], ['a new note', '']);
});
