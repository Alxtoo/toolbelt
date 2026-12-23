// node --test scripts/ : keyboard actions and late replies while searching (src/modules/clipboard/generation.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { enterGuard } from '../src/lib/commandbar.ts';
import { generations } from '../src/modules/clipboard/generation.ts';

function setup() {
  const shown = [], acted = [], reply = {};
  let rows = [];
  const g = generations((r, first) => ((rows = r), shown.push([r.join(), first])));
  return {
    g, shown, acted, reply,
    ask: (name, fresh = true) => g.load(() => new Promise((ok, no) => (reply[name] = { ok, no })), fresh),
    enter: () => g.whenReady(() => acted.push(rows[0])),
  };
}
const flush = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };

test('Enter pressed too early runs once, on the first result of the new search', async () => {
  const s = setup();
  s.ask('a');
  s.reply.a.ok(['old']);
  await flush();
  s.ask('b');
  assert.equal(s.g.ready(), false, 'Delete and Ctrl+P do nothing meanwhile');
  s.enter();
  s.enter();
  assert.deepEqual(s.acted, [], 'not on the previous results');
  s.reply.b.ok(['new', 'x']);
  await flush();
  assert.deepEqual(s.acted, ['new']);
  assert.equal(s.g.ready(), true);
  s.enter();
  assert.deepEqual(s.acted, ['new', 'new'], 'at once when loaded');
});

test('a second Enter meant for a command is dropped when pressed, however late the empty box answers', async () => {
  let now = 0;
  const guard = enterGuard(() => now);
  const s = setup();
  const press = (query) => !guard.extra(query) && s.enter(); // as Card.svelte's keydown
  s.ask('fresh page');
  press('');
  s.reply['fresh page'].ok(['clip']);
  await flush();
  assert.deepEqual(s.acted, ['clip'], 'the first half second of a page is like any other');
  now = 1000;
  guard.emptied(); // the timer started
  s.ask('emptied');
  now = 1100;
  press('');
  now = 1700;
  s.reply.emptied.ok(['unrelated']);
  await flush();
  assert.deepEqual(s.acted, ['clip'], 'nothing pasted');
  press('');
  assert.deepEqual(s.acted, ['clip', 'unrelated'], 'a new press works');
  guard.emptied();
  press('typed');
  assert.equal(s.acted.length, 3, 'so does one on a text typed since');
});

test('a changed query forgets the waiting Enter', async () => {
  const s = setup();
  s.ask('a');
  s.enter();
  s.ask('ab');
  s.reply.a.ok(['a']);
  s.reply.ab.ok(['ab']);
  await flush();
  assert.deepEqual([s.acted, s.shown], [[], [['ab', true]]]);
});

test('late replies are dropped, across searches and reloads', async () => {
  const s = setup();
  s.ask('a');
  s.ask('b');
  s.reply.b.ok(['b']);
  await flush();
  s.reply.a.ok(['a']);
  await flush();
  s.ask('b1', false);
  s.ask('b2', false);
  assert.equal(s.g.ready(), true, 'a reload keeps the rows usable');
  s.reply.b2.ok(['b2']);
  await flush();
  s.reply.b1.ok(['b1']);
  await flush();
  assert.deepEqual(s.shown, [['b', true], ['b2', false]]);
});

test('a reload during a search counts as its first result', async () => {
  const s = setup();
  s.ask('a');
  s.enter();
  s.ask('a again', false);
  s.reply['a again'].ok(['a2']);
  await flush();
  s.reply.a.ok(['a1']);
  await flush();
  assert.deepEqual([s.shown, s.acted], [[['a2', true]], ['a2']]);
});

test('a failed load: the current one is reported and drops Enter, an outdated one is silent', async () => {
  const s = setup();
  const old = s.ask('a');
  const cur = s.ask('b');
  s.enter();
  s.reply.a.no(new Error('old'));
  await old;
  s.reply.b.no(new Error('busy'));
  await assert.rejects(cur, /busy/);
  assert.equal(s.g.ready(), false);
  s.ask('b again', false);
  s.reply['b again'].ok(['b']);
  await flush();
  assert.deepEqual([s.shown, s.acted], [[['b', true]], []]);
});
