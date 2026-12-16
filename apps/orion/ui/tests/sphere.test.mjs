import test from 'node:test';
import assert from 'node:assert/strict';
import { sphereNext } from '../js/state.js';

test('flujo normal: idle -> processing -> responding -> idle', () => {
  let s = 'idle';
  s = sphereNext(s, 'send'); assert.equal(s, 'processing');
  s = sphereNext(s, 'started'); assert.equal(s, 'processing');
  s = sphereNext(s, 'delta'); assert.equal(s, 'responding');
  s = sphereNext(s, 'usage'); assert.equal(s, 'responding');
  s = sphereNext(s, 'done'); assert.equal(s, 'idle');
});
test('error y cancelación', () => {
  assert.equal(sphereNext('responding', 'error'), 'error');
  assert.equal(sphereNext('error', 'send'), 'processing');
  assert.equal(sphereNext('processing', 'cancelled'), 'idle');
});
test('consejo y eventos desconocidos', () => {
  assert.equal(sphereNext('processing', 'council_member'), 'responding');
  assert.equal(sphereNext('processing', 'council_synthesis'), 'responding');
  assert.equal(sphereNext('idle', 'zzz'), 'idle');
});
