// node --test scripts/ : the Settings autosave helpers (src/lib/autosave.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { invalid, merge, serial } from '../src/lib/autosave.ts';

test('saves run one at a time, in call order, past a failure', async () => {
  const one = serial();
  const log = [];
  const wait = (ms, v, fail) => () => new Promise((ok, no) => setTimeout(() => (log.push(v), fail ? no(new Error(v)) : ok(v)), ms));
  const a = one(wait(30, 'a'));
  const b = one(wait(1, 'b', true));
  const c = one(wait(1, 'c'));
  assert.equal(await a, 'a');
  await assert.rejects(b);
  assert.equal(await c, 'c');
  assert.deepEqual(log, ['a', 'b', 'c']);
});

test('history limit is checked before saving', () => {
  assert.equal(invalid('history_limit', 500), null);
  assert.equal(invalid('history_limit', 1), null);
  assert.equal(invalid('history_limit', 100000), null);
  for (const v of [0, -1, 1.5, 100001, null, undefined, NaN, '500']) assert.ok(invalid('history_limit', v), String(v));
  assert.equal(invalid('hotkey', ''), null, 'hotkeys are checked by Rust, which registers them');
});

test('saved settings merge into the form without clobbering edits', () => {
  const form = { hotkey: 'Ctrl+Q', history_limit: 0, theme: 'subtle', check_updates: true, ocr_hotkey: 'Ctrl+Alt+Shift+T' };
  const errs = { history_limit: 'Enter a whole number', hotkey: 'taken' };
  const saved = {
    hotkey: 'Ctrl+Shift+Space', history_limit: 500, theme: 'bold', check_updates: false, ocr_hotkey: 'Ctrl+Alt+Shift+T',
    hotkey_errors: { ocr_hotkey: 'Ctrl+Alt+Shift+T (copy text from screen) is already used by another app', hotkey: 'old' },
  };
  const m = merge(form, errs, saved, (f) => f === 'check_updates');
  // A refused value stays with its error; another window's change (theme) arrives; a field being saved keeps its value.
  assert.equal(m.form.history_limit, 0);
  assert.equal(m.form.hotkey, 'Ctrl+Q');
  assert.equal(m.form.theme, 'bold');
  assert.equal(m.form.check_updates, true);
  assert.deepEqual(m.errs, { history_limit: 'Enter a whole number', hotkey: 'taken', ocr_hotkey: saved.hotkey_errors.ocr_hotkey });
  // Once the field shows the saved value again, its old error goes and Rust's (if any) shows.
  const back = merge({ ...form, hotkey: 'Ctrl+Shift+Space' }, errs, saved, () => false);
  assert.equal(back.errs.hotkey, 'old');
});
