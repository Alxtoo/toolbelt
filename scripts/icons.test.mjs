// node --test scripts/ : in-app icons (src/lib/icons.ts, src/lib/Icon.svelte).
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { icons } from '../src/lib/icons.ts';

test('every mapped Lucide icon exists, and Icon.svelte bundles exactly the mapped ones', () => {
  const glob = readFileSync(new URL('../src/lib/Icon.svelte', import.meta.url), 'utf8').match(/icons\/\{([^}]+)\}\.svelte/)[1].split(',');
  assert.deepEqual([...glob].sort(), [...new Set(Object.values(icons))].sort());
  for (const f of glob) {
    const src = readFileSync(new URL(`../node_modules/@lucide/svelte/dist/icons/${f}.svelte`, import.meta.url), 'utf8');
    assert.match(src, /__iconData/, f);
  }
  assert.ok(existsSync(new URL('../node_modules/@lucide/svelte/package.json', import.meta.url)));
});
