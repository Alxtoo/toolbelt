// node --test scripts/ : icon hinting (src/lib/hint.ts).
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { hint, path } from '../src/lib/hint.ts';

const DIR = new URL('../node_modules/@lucide/svelte/dist/icons/', import.meta.url);
const lucide = (f) => JSON.parse(readFileSync(new URL(f, DIR), 'utf8').match(/__iconData = (\{.*?\});/s)[1]).node;

test('identity snapping keeps the geometry (compact arc flags, relative and implicit commands)', () => {
  assert.equal(path('M12 5v16', (v) => v), 'M12 5L12 21');
  assert.equal(path('M20 19A2 2 0 0022 17', (v) => v), 'M20 19A2 2 0 0 0 22 17');
  assert.equal(path('m1 2 3 4h1zl1 1', (v) => v), 'M1 2L4 6L5 6ZL2 3');
  assert.equal(path('M4 16c-1.1 0-2-.9-2-2', (v) => v), 'M4 16C2.9 16 2 15.1 2 14');
});

test('points land on the device grid: pixel centres for odd strokes, pixel edges for even', () => {
  const k = 18 / 24; // 14 CSS px at 125 %: an 18 px box
  const [[, even]] = hint([['line', { x1: 5, y1: 3, x2: 5, y2: 21 }]], 18, 2);
  for (const v of [even.x1, even.y1, even.y2]) assert.ok(Math.abs(v * k - Math.round(v * k)) < 0.01, String(v));
  const [[, odd]] = hint([['circle', { cx: 12, cy: 12, r: 10 }]], 14, 1);
  const k1 = 14 / 24;
  assert.ok(Math.abs(((odd.cx * k1) % 1) - 0.5) < 0.01);
  assert.ok(Math.abs(odd.r * k1 - Math.round(odd.r * k1)) < 0.01);
});

test('every Lucide icon parses and hints at 100 / 125 / 150 %', () => {
  const files = readdirSync(DIR).filter((f) => f.endsWith('.svelte'));
  assert.ok(files.length > 1000);
  for (const f of files) for (const [px, w] of [[14, 1], [18, 2], [21, 2]]) assert.doesNotThrow(() => hint(lucide(f), px, w), f);
});
