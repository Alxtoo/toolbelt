import assert from 'node:assert/strict';
import { readFileSync, readdirSync, existsSync } from 'node:fs';
import { test } from 'node:test';

const root = new URL('../src-tauri/', import.meta.url);
const read = (path) => readFileSync(new URL(path, root), 'utf8');
const json = (path) => JSON.parse(read(path));
const permission = (name) => `allow-${name.replaceAll('_', '-')}`;
const commands = [...read('build.rs').matchAll(/^    "(\w+)",/gm)].map((m) => m[1]);
const flyout = json('capabilities/flyout.json');
const main = json('capabilities/main.json');
const quick = json('capabilities/quick.json');
const quickCommands = ['quick_list', 'quick_copy', 'quick_close'];
const flyoutCommands = [
  'get_settings', 'flyout_layout_save', 'open_main', 'hide_flyout', 'paste_session', 'clip_list', 'clip_thumb', 'clip_delete', 'clip_pin', 'clip_paste', 'snippet_paste', 'flyout_search',
  'timer_list', 'timer_add', 'timer_preview', 'timer_create', 'timer_cancel', 'timer_dismiss', 'timer_snooze', 'mail_status', 'mail_copy',
  'media_state', 'media_play_pause', 'media_next', 'media_prev', 'media_seek', 'media_volume_get', 'media_volume_set', 'awake_get', 'awake_set', 'ocr_start', 'color_start',
  'convert_history', 'convert_record', 'log_frontend_error',
];

test('every registered app command participates in the ACL', () => {
  const handler = read('src/lib.rs').split('.invoke_handler(tauri::generate_handler![')[1].split('])')[0];
  const registered = handler.split('\n').map((l) => l.trim()).filter((l) => l && !l.startsWith('//'))
    .map((l) => l.replace(/,$/, '').split('::').at(-1));
  assert.deepEqual(commands.toSorted(), registered.toSorted());
  assert.equal(new Set(commands).size, commands.length);
  for (const command of commands) {
    assert.ok([flyout, main, quick].some((c) => c.permissions.includes(permission(command))), command);
  }
});

test('only the flyout and quick UI command surfaces are granted; no broad plugin authority', () => {
  assert.deepEqual(readdirSync(new URL('capabilities/', root)).sort(), ['flyout.json', 'main.json', 'quick.json']);
  assert.deepEqual(flyout.windows, ['flyout']);
  assert.deepEqual(main.windows, ['main']);
  assert.deepEqual(quick.windows, ['quick']);
  // The recent copies menu: exactly these, the events and visibility main.ts reads included.
  assert.deepEqual([...quick.permissions].sort(), [
    'core:event:allow-listen', 'core:event:allow-unlisten', 'core:window:allow-is-visible', 'core:window:allow-is-minimized',
    ...['get_settings', ...quickCommands, 'clip_thumb', 'snippet_copy', 'log_frontend_error'].map(permission),
  ].sort());
  assert.deepEqual(flyout.permissions.filter((p) => !p.startsWith('core:')).sort(), flyoutCommands.map(permission).sort());
  assert.deepEqual(main.permissions.filter((p) => !p.startsWith('core:')).sort(),
    commands.filter((c) => !['hide_flyout', 'paste_session', 'clip_paste', 'snippet_paste', 'flyout_search', 'timer_preview', 'flyout_layout_save', 'media_volume_get', 'media_volume_set', ...quickCommands].includes(c)).map(permission).sort());
  for (const c of [flyout, main, quick]) {
    assert.equal(c.remote, undefined);
    assert.ok(c.permissions.every((p) => p.startsWith('allow-') || /^core:(app|event|window):allow-/.test(p)));
  }
  for (const command of ['start-dragging', 'minimize', 'toggle-maximize', 'internal-toggle-maximize', 'close', 'is-maximized']) {
    assert.ok(main.permissions.includes(`core:window:allow-${command}`));
    assert.ok(!flyout.permissions.includes(`core:window:allow-${command}`));
  }
  for (const p of ['core:app:allow-version', 'core:event:allow-emit-to']) {
    assert.ok(main.permissions.includes(p));
    assert.ok(!flyout.permissions.includes(p));
  }
});

test('compiled Tauri ACL contains the split capabilities and command definitions', {
  skip: !existsSync(new URL('gen/schemas/acl-manifests.json', root)) && 'run cargo test/build first',
}, () => {
  const manifests = json('gen/schemas/acl-manifests.json');
  const app = manifests['__app-acl__'];
  assert.ok(app, 'app commands must no longer bypass ACL resolution');
  for (const command of commands) {
    assert.deepEqual(app.permissions[permission(command)].commands.allow, [command]);
  }
  const capabilities = json('gen/schemas/capabilities.json');
  for (const c of [flyout, main, quick]) {
    assert.deepEqual(capabilities[c.identifier].windows, c.windows);
    const compiled = capabilities[c.identifier].permissions.map((p) => typeof p === 'string' ? p : p.identifier);
    assert.deepEqual(compiled.sort(), [...c.permissions].sort());
  }
});
