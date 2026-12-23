// node --test scripts/ : the repeat labels of alarms (src/modules/timers/types.ts, AL-3).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DAYS, clock, dayNames, repeats } from '../src/modules/timers/types.ts';

test('repeat labels', () => {
  assert.deepEqual([127, 31, 96, 5, 64, 0].map(dayNames), ['Every day', 'Weekdays', 'Weekends', 'Mon, Wed', 'Sun', '']);
  assert.equal(DAYS.length, 7);
  const at = clock(new Date(2026, 11, 23, 7, 30).getTime());
  assert.equal(repeats({ repeat_days: 5, repeat_at: 450 }), `Mon, Wed · ${at}`);
  assert.equal(repeats({ repeat_days: 127, repeat_at: 0 }), `Every day · ${clock(new Date(2026, 11, 23).getTime())}`);
  assert.equal(repeats({ repeat_days: 0, repeat_at: 450 }), '', 'a fired occurrence or a one-shot');
  assert.equal(repeats({ repeat_days: 0, repeat_at: null }), '');
});
