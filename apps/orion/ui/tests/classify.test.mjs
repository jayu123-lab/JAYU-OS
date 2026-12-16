import test from 'node:test';
import assert from 'node:assert/strict';
import { quotaLabel, usedPercent, errorMessage, normalizeError, authInfo, modelDisabledReason, pickDefaultModel, seatProblem, initialSelection, councilProblem, mergeStatuses, statusBadge, providerProblem } from '../js/state.js';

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

// --- #12: nunca se sustituye el proveedor ni el modelo elegidos ---
const ok = (provider) => ({ provider, probed: true, auth: { state: 'connected' } });
const free = (id, extra = {}) => ({ id, display_name: id, cost: 'plan_included', authorized: true, ...extra });

test('seatProblem: elección válida no tiene motivo', () => {
  assert.equal(seatProblem('opencode', 'm1', [ok('opencode')], { opencode: [free('m1')] }, {}), null);
});
test('seatProblem: proveedor que deja de estar conectado queda bloqueado con motivo', () => {
  const st = [{ provider: 'opencode', probed: true, auth: { state: 'expired' } }, ok('openai-gpt')];
  const models = { opencode: [free('m1')], 'openai-gpt': [free('g1')] };
  const why = seatProblem('opencode', 'm1', st, models, {});
  assert.match(why, /OpenCode no disponible/);
  assert.match(why, /caducada/);
});
test('seatProblem: modelo que desaparece o deja de estar autorizado', () => {
  const st = [ok('opencode')];
  assert.match(seatProblem('opencode', 'm1', st, { opencode: [free('m2')] }, {}), /ya no está disponible/);
  assert.match(seatProblem('opencode', 'm1', st, { opencode: [free('m1', { authorized: false })] }, {}), /No autorizado/);
});
test('seatProblem: coste desconocido de GPT muestra la evidencia del backend', () => {
  const st = [ok('openai-gpt')];
  const m = free('g1', { cost: 'unknown', cost_evidence: 'no verificable por modelo' });
  assert.match(seatProblem('openai-gpt', 'g1', st, { 'openai-gpt': [m] }, {}), /no verificable por modelo/);
});
test('seatProblem: bloqueo del backend y estado sin comprobar', () => {
  const blocked = [{ provider: 'openai-codex', auth: { state: 'blocked', reason: 'unified_exec está activa' } }];
  assert.match(seatProblem('openai-codex', 'x', blocked, {}, {}), /unified_exec/);
  const unprobed = [{ provider: 'google-gemini', probed: false, auth: { state: 'unknown', reason: 'Sin comprobar. Pulsa «Comprobar» para consultar.' } }];
  assert.match(seatProblem('google-gemini', 'x', unprobed, {}, {}), /Sin comprobar/);
  assert.equal(statusBadge(unprobed[0]).label, 'Sin comprobar');
  assert.match(seatProblem('opencode', 'x', [ok('opencode')], {}, { opencode: 'Pendiente de verificación' }), /Pendiente de verificación/);
});
test('initialSelection: solo si no hay elección; nunca sustituye', () => {
  const st = [{ provider: 'openai-gpt', auth: { state: 'unknown' } }, ok('opencode')];
  const models = { opencode: [free('m1')] };
  assert.deepEqual(initialSelection(st, models, { provider: null }), { provider: 'opencode', model: 'm1' });
  assert.equal(initialSelection(st, models, { provider: 'openai-gpt' }), null);
  assert.equal(initialSelection([], {}, { provider: null }), null);
});
test('councilProblem: máximo 3 proveedores distintos entre miembros y sintetizador', () => {
  const ids = ['openai-gpt', 'openai-codex', 'google-gemini', 'opencode'];
  const st = ids.map(ok);
  const models = Object.fromEntries(ids.map((i) => [i, [free('m')]]));
  const seat = (provider) => ({ provider, model: 'm' });
  assert.equal(councilProblem([seat(ids[0]), seat(ids[1])], seat(ids[1]), 3, st, models, {}), null);
  assert.match(councilProblem([seat(ids[0]), seat(ids[1]), seat(ids[2])], seat(ids[3]), 3, st, models, {}), /como máximo 3/i);
  assert.match(councilProblem([seat(ids[0]), seat(ids[0])], seat(ids[0]), 3, st, models, {}), /repetirse/);
  assert.match(councilProblem([], seat(ids[0]), 3, st, models, {}), /al menos un participante/);
  const down = [{ provider: ids[1], probed: true, auth: { state: 'not_connected' } }, ok(ids[0])];
  assert.match(councilProblem([seat(ids[0])], seat(ids[1]), 3, down, models, {}), /no disponible/);
});
test('mergeStatuses conserva lo último y actualiza solo un proveedor', () => {
  const cur = [ok('a'), ok('b')];
  const merged = mergeStatuses(cur, [{ provider: 'b', auth: { state: 'expired' } }]);
  assert.equal(merged.length, 2);
  assert.equal(merged[0], cur[0]);
  assert.equal(merged[1].auth.state, 'expired');
});
test('no-sondeo: el estado sin comprobar no cuenta como conectado ni lanza nada', () => {
  assert.match(providerProblem({ probed: false, auth: { state: 'unknown', reason: 'Sin comprobar. Pulsa «Comprobar» para consultar.' } }), /Comprobar/);
  assert.match(errorMessage({ kind: 'busy' }), /petición en curso/);
  assert.match(errorMessage({ kind: 'invalid_council' }), /3 proveedores/);
});
