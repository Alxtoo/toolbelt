// node --test scripts/ : what the page reports to the log (src/lib/ipc.ts, LG-1), and the media state load that Rust may
// refuse (src/modules/media/types.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { invoke, rejection, scriptError } from '../src/lib/ipc.ts';
import { track } from '../src/modules/media/types.ts';

let answer;
globalThis.window = {
  __TAURI_INTERNALS__: { invoke: (cmd, args) => answer(cmd, args), transformCallback: (cb) => cb },
  __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} },
};
const refuse = async (cmd, reason) => {
  answer = () => Promise.reject(reason);
  await assert.rejects(invoke(cmd), (r) => r === reason, 'the caller still gets the reason itself');
};

test('an uncaught refusal names its command and why, never the message', async () => {
  await refuse('note_get', 'No such note: secret title');
  await refuse('media_state', 'The device is not ready');
  assert.deepEqual(rejection('No such note: secret title'), { kind: 'error', at: '', command: 'note_get' });
  assert.deepEqual(rejection('The device is not ready'), { kind: 'error', at: '', command: 'media_state' });
  await refuse('clip_list', 'Command clip_list not allowed by ACL');
  assert.equal(rejection('Command clip_list not allowed by ACL').kind, 'acl');
  await refuse('clip_list', 'clip_list not allowed on window "quick"');
  assert.equal(rejection('clip_list not allowed on window "quick"').kind, 'acl');
  const fields = { hotkey: 'taken' };
  await refuse('save_settings', fields);
  assert.equal(rejection(fields).command, 'save_settings');
});

test('two commands refused alike are both named', async () => {
  await refuse('scratch_get', 'busy');
  await refuse('note_list', 'busy');
  assert.deepEqual([rejection('busy').command, rejection('busy').command].sort(), ['note_list', 'scratch_get']);
  assert.deepEqual(rejection('busy'), { kind: 'string', at: '?' }, 'not one of ours any more');
});

test('script errors: type and location only', () => {
  const e = new TypeError('secret');
  e.stack = 'TypeError: secret\n    at f (http://tauri.localhost/assets/index-DfHyxMgq.js:12:345)\n    at g (http://tauri.localhost/assets/Main-DfHyxMgq.js:1:2)';
  assert.deepEqual(rejection(e), { kind: 'TypeError', at: 'assets/index-DfHyxMgq.js:12:345' });
  const at = { filename: 'http://tauri.localhost/assets/Main-DfHyxMgq.js', lineno: 3, colno: 4 };
  assert.deepEqual(scriptError({ error: e, message: 'secret', ...at }), { kind: 'TypeError', at: 'assets/Main-DfHyxMgq.js:3:4' });
});

test('the ResizeObserver notice is ignored', () => {
  const at = { filename: 'http://tauri.localhost/', lineno: 0, colno: 0 };
  for (const message of ['ResizeObserver loop completed with undelivered notifications.', 'ResizeObserver loop limit exceeded'])
    assert.equal(scriptError({ error: null, message, ...at }), null);
  assert.ok(scriptError({ error: null, message: 'Script error.', ...at }));
});

// An unhandled rejection fails the test run, which is what this used to be.
test('a refused media state keeps the last one', async () => {
  const handlers = {};
  let state = { title: 'one' };
  answer = async (cmd, args) => {
    if (cmd === 'plugin:event|listen') return void (handlers[args.event] = args.handler);
    if (state === null) throw 'The device is not ready';
    return state;
  };
  const got = [];
  const tick = () => new Promise((r) => setTimeout(r, 5));
  track((v) => got.push(v?.title));
  await tick();
  state = null;
  handlers['media-changed']({});
  await tick();
  assert.deepEqual(got, ['one']);
  state = { title: 'two' };
  handlers['media-changed']({});
  await tick();
  assert.deepEqual(got, ['one', 'two']);
});
