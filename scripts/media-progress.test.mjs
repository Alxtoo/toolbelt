// node --test scripts/ : checks the pure progress extrapolation used by the media cards.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { progress } from '../src/modules/media/types.ts';

test('progress', () => {
  const t = { position: 30_000, duration: 120_000, updated_at: 1_000_000 };
  assert.equal(progress(t, false, 1_060_000), 0.25); // paused: no extrapolation
  assert.equal(progress(t, true, 1_030_000), 0.5); // playing: +30 s
  assert.equal(progress(t, true, 9_000_000), 1); // clamped at the end
  assert.equal(progress(t, true, 900_000), 0.25); // clock behind the report: never goes back
  assert.equal(progress({ ...t, updated_at: 0 }, true, 1_030_000), 0.25); // unknown report time
  assert.equal(progress({ ...t, duration: 0 }, true, 1_030_000), 0);
});
