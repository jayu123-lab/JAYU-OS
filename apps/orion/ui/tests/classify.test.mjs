import test from 'node:test';
import assert from 'node:assert/strict';
import { quotaLabel, usedPercent, errorMessage, normalizeError, authInfo, modelDisabledReason, pickDefaultModel } from '../js/state.js';

test('etiquetas de consumo', () => {
  assert.equal(quotaLabel({ source: 'official' }), 'Cuota oficial');
  assert.equal(quotaLabel({ source: 'local_estimate' }), 'Estimación local');
  assert.equal(quotaLabel({ source: 'unknown' }), 'Dato desconocido');
  assert.equal(quotaLabel(undefined), 'Dato desconocido');
});
test('porcentaje acotado', () => {
  assert.equal(usedPercent({ used_percent: 140 }), 100);
  assert.equal(usedPercent({}), null);
  assert.equal(usedPercent({ used_percent: 42 }), 42);
});
test('mensajes de error', () => {
  assert.match(errorMessage({ kind: 'quota_exhausted' }), /cuota/i);
  assert.match(errorMessage({ kind: 'rate_limited' }), /Demasiadas/);
  assert.match(errorMessage({ kind: 'raro', detail: 'x' }), /raro.*x/);
  assert.match(errorMessage(undefined), /desconocido/i);
});
test('normalizar errores de invoke', () => {
  assert.equal(normalizeError({ kind: 'timeout' }).kind, 'timeout');
  assert.equal(normalizeError('{"kind":"blocked","detail":"d"}').kind, 'blocked');
  assert.equal(normalizeError('texto').kind, 'unknown');
});
test('autenticación y modelos', () => {
  assert.equal(authInfo('connected').tone, 'ok');
  assert.equal(authInfo('loquesea').label, 'Desconocido');
  assert.ok(modelDisabledReason({ cost: 'paid', authorized: true }));
  assert.ok(modelDisabledReason({ cost: 'unknown', authorized: true }));
  assert.ok(modelDisabledReason({ cost: 'free', authorized: false }));
  assert.equal(modelDisabledReason({ cost: 'plan_included', authorized: true }), null);
  assert.equal(pickDefaultModel([{ id: 'a', cost: 'paid', authorized: true, is_default: true }, { id: 'b', cost: 'free', authorized: true }]), 'b');
});
