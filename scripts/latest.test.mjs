// node --test scripts/ : the live-slider throttle (src/lib/latest.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { latest } from '../src/lib/latest.ts';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

test('latest: throttled, one call at a time, the last value always sent', async () => {
  const sent = [];
  let inFlight = 0, overlap = false;
  const push = latest(async (v) => {
    overlap ||= inFlight > 0;
    inFlight++;
    sent.push([v, Date.now()]);
    await sleep(30); // a slow backend
    inFlight--;
  }, 20);
  for (let v = 0; v <= 50; v++) {
    push(v);
    await sleep(2);
  }
  await sleep(150);
  assert.equal(overlap, false, 'calls never overlap');
  assert.equal(sent.at(-1)[0], 50, 'the last value is applied');
  assert.ok(sent.length < 20, `values in between are dropped (${sent.length} calls)`);
  for (let i = 1; i < sent.length; i++) assert.ok(sent[i][1] - sent[i - 1][1] >= 19, 'at most one call per gap');
  const values = sent.map(([v]) => v);
  assert.deepEqual(values, [...values].sort((a, b) => a - b), 'in order');
});

test('latest: a failing call does not stop later ones', async () => {
  const sent = [];
  const push = latest(async (v) => {
    sent.push(v);
    if (v === 1) throw new Error('nope');
  }, 5);
  push(1);
  await sleep(20);
  push(2);
  await sleep(20);
  assert.deepEqual(sent, [1, 2]);
});
