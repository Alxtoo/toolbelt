// node --test scripts/ : in-app icons (src/lib/icons.ts, src/lib/Icon.svelte).
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { icons, nearest } from '../src/lib/icons.ts';

const DIR = new URL('../node_modules/@fluentui/svg-icons/icons/', import.meta.url);
const all = readdirSync(DIR);
const sizes = (base) => all.flatMap((f) => (f.match(new RegExp(`^${base}_(\\d+)_regular\\.svg$`)) ?? []).slice(1).map(Number));

test('nearest design size, ties to the larger', () => {
  const s = [12, 16, 20, 24, 28, 32, 48];
  assert.equal(nearest(s, 16), 16); // 16 px at 100 %
  assert.equal(nearest(s, 20), 20); // 16 px at 125 %
  assert.equal(nearest(s, 24), 24); // 16 px at 150 %
  assert.equal(nearest(s, 15), 16); // 12 px at 125 %
  assert.equal(nearest(s, 18), 20); // 12 px at 150 %: a tie
  assert.equal(nearest(s, 30), 32); // 20 px at 150 %: a tie
  assert.equal(nearest(s, 100), 48);
  assert.equal(nearest([16, 20, 24], 12), 16);
});

test('every icon exists, single colour, and Icon.svelte bundles exactly the mapped ones', () => {
  const glob = readFileSync(new URL('../src/lib/Icon.svelte', import.meta.url), 'utf8').match(/icons\/\{([^}]+)\}_\{/)[1].split(',');
  assert.deepEqual([...glob].sort(), [...new Set(Object.values(icons))].sort());
  for (const base of glob) {
    const s = sizes(base);
    assert.ok(s.includes(16) && s.includes(20) && s.includes(24), `${base}: ${s}`);
    for (const n of s) {
      const svg = readFileSync(new URL(`${base}_${n}_regular.svg`, DIR), 'utf8');
      assert.match(svg, new RegExp(`^<svg [^>]*viewBox="0 0 ${n} ${n}">`), `${base}_${n}`);
      assert.doesNotMatch(svg, /fill=|stroke|<svg[\s\S]*<svg/, `${base}_${n}`);
    }
  }
});
