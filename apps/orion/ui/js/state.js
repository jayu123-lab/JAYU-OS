// Lógica pura y estado compartido. No toca el DOM (se prueba con node --test).

export const PROVIDERS = [
  { id: 'openai-gpt', name: 'GPT' },
  { id: 'openai-codex', name: 'Codex' },
  { id: 'google-gemini', name: 'Gemini' },
  { id: 'opencode', name: 'OpenCode' },
];

export const MODES = [
  { id: 'individual', name: 'Individual' },
  { id: 'cross_review', name: 'Revisión cruzada' },
  { id: 'council', name: 'Consejo ORION' },
];

export function providerName(id) {
  const p = PROVIDERS.find((x) => x.id === id);
  return p ? p.name : String(id || 'Proveedor');
}

// --- Esfera: máquina de estados ---
export const SPHERE_STATES = ['idle', 'processing', 'responding', 'error'];

export function sphereNext(current, kind) {
  switch (kind) {
    case 'send':
    case 'started':
    case 'usage':
      return kind === 'usage' ? current : 'processing';
    case 'delta':
    case 'council_member':
    case 'council_synthesis':
      return 'responding';
    case 'done':
    case 'cancelled':
    case 'reset':
      return 'idle';
    case 'error':
      return 'error';
    default:
      return current;
  }
}

// --- Etiquetas de consumo ---
export function quotaLabel(quota) {
  const s = quota && quota.source;
  if (s === 'official') return 'Cuota oficial';
  if (s === 'local_estimate') return 'Estimación local';
  return 'Dato desconocido';
}

export function usedPercent(quota) {
  const v = quota && quota.used_percent;
  if (typeof v !== 'number' || !Number.isFinite(v)) return null;
  return Math.max(0, Math.min(100, v));
}

// --- Autenticación ---
const AUTH = {
  not_installed: ['No instalado', 'off'],
  not_connected: ['Sin conectar', 'off'],
  pending: ['Pendiente', 'warn'],
  connected: ['Conectado', 'ok'],
  expired: ['Caducado', 'warn'],
  blocked: ['Bloqueado', 'err'],
  unknown: ['Desconocido', 'off'],
};

export function authInfo(state) {
  const a = AUTH[state] || AUTH.unknown;
  return { label: a[0], tone: a[1] };
}

// Etiqueta de un estado: distingue «sin comprobar» de un error real.
export function statusBadge(status) {
  const st = status && status.auth && status.auth.state;
  if (!status) return { label: 'Sin datos', tone: 'off' };
  if (st === 'unknown' && status.probed === false) return { label: 'Sin comprobar', tone: 'off' };
  return authInfo(st);
}

export function isConnected(status) {
  return !!(status && status.auth && status.auth.state === 'connected');
}

// --- Modelos ---
export function costLabel(cost) {
  return ({ free: 'Gratis', plan_included: 'Incluido en el plan', paid: 'De pago', unknown: 'Coste desconocido' })[cost] || 'Coste desconocido';
}

// Devuelve null si el modelo se puede usar; si no, el motivo.
export function modelDisabledReason(m) {
  if (!m) return 'Modelo no disponible';
  if (m.cost === 'paid') return 'De pago: no se usa';
  if (m.cost !== 'free' && m.cost !== 'plan_included') return 'Coste desconocido: no se usa';
  if (!m.authorized) return 'No autorizado (Configuración > Modelos)';
  return null;
}

export function pickDefaultModel(models) {
  const ok = (models || []).filter((m) => !modelDisabledReason(m));
  const d = ok.find((m) => m.is_default) || ok[0];
  return d ? d.id : null;
}

// --- Selección de proveedor y modelo (#12) ---
// Regla: ORION NUNCA cambia por su cuenta el proveedor ni el modelo elegidos.
// Si dejan de estar disponibles se quedan elegidos, marcados "no disponible", y
// Enviar se bloquea con el motivo hasta que el usuario elija otro expresamente.

// Motivo por el que un proveedor no se puede usar ahora, o null si se puede.
export function providerProblem(status) {
  if (!status) return 'Sin datos del proveedor. Pulsa «Comprobar».';
  const a = status.auth || {};
  switch (a.state) {
    case 'connected': return null;
    case 'unknown': return a.reason || 'Sin comprobar. Pulsa «Comprobar» para consultar.';
    case 'blocked': return a.reason ? `Bloqueado: ${a.reason}` : 'Bloqueado por el proveedor.';
    case 'not_installed': return `No instalado${a.hint ? `: ${a.hint}` : '.'}`;
    case 'not_connected': return 'Sin conectar. Conéctalo en Configuración > Cuentas.';
    case 'expired': return 'Sesión caducada. Vuelve a conectar en Configuración > Cuentas.';
    case 'pending': return 'Inicio de sesión pendiente.';
    default: return 'Estado desconocido. Pulsa «Comprobar».';
  }
}

// Motivo por el que (proveedor, modelo) no se puede usar, o null si se puede.
// `modelsByProvider[p]` es la lista cargada (undefined = aún no cargada);
// `modelErrors[p]` el motivo si cargarla falló (p. ej. el bloqueo del backend).
export function seatProblem(provider, model, statuses, modelsByProvider, modelErrors) {
  if (!provider) return 'Elige un proveedor.';
  const why = providerProblem((statuses || []).find((s) => s.provider === provider));
  if (why) return `${providerName(provider)} no disponible. ${why}`;
  const list = modelsByProvider && modelsByProvider[provider];
  if (modelErrors && modelErrors[provider]) return `${providerName(provider)}: ${modelErrors[provider]}`;
  if (!model) return 'Elige un modelo.';
  if (!list) return `Modelos de ${providerName(provider)} sin cargar. Pulsa «Comprobar».`;
  const m = list.find((x) => x.id === model);
  if (!m) return `El modelo ${model} ya no está disponible. Elige otro.`;
  const why2 = modelDisabledReason(m);
  if (!why2) return null;
  const evidence = m.cost === 'unknown' && m.cost_evidence ? ` (${m.cost_evidence})` : '';
  return `${m.display_name || m.id}: ${why2}${evidence}`;
}

// Primera elección (solo si el usuario aún no ha elegido nada): el primer
// proveedor conectado y su modelo por defecto. No sustituye nada ya elegido.
export function initialSelection(statuses, modelsByProvider, current) {
  if (current && current.provider) return null;
  for (const p of PROVIDERS) {
    const st = (statuses || []).find((s) => s.provider === p.id);
    if (!st || providerProblem(st)) continue;
    const model = pickDefaultModel(modelsByProvider && modelsByProvider[p.id]);
    if (model) return { provider: p.id, model };
  }
  return null;
}

// Motivo por el que no se puede lanzar el Consejo, o null. Participantes y
// sintetizador: como mucho `max` proveedores distintos.
export function councilProblem(members, synthesizer, max, statuses, modelsByProvider, modelErrors) {
  if (!members || !members.length) return 'Elige al menos un participante.';
  if (!synthesizer) return 'Elige el sintetizador.';
  const providers = new Set([...members.map((m) => m.provider), synthesizer.provider]);
  if (members.length !== new Set(members.map((m) => m.provider)).size) return 'Un proveedor no puede repetirse entre los participantes.';
  if (providers.size > max) return `Como máximo ${max} proveedores distintos entre participantes y sintetizador.`;
  for (const seat of [...members, synthesizer]) {
    const why = seatProblem(seat.provider, seat.model, statuses, modelsByProvider, modelErrors);
    if (why) return why;
  }
  return null;
}

// Fusiona una respuesta parcial de hub_status (un solo proveedor) con la última conocida.
export function mergeStatuses(current, incoming) {
  const out = [...(current || [])];
  for (const item of incoming || []) {
    const i = out.findIndex((s) => s.provider === item.provider);
    if (i >= 0) out[i] = item; else out.push(item);
  }
  return out;
}

// --- Errores ---
const ERRORS = {
  not_connected: 'El proveedor no está conectado. Conéctalo en Configuración > Cuentas.',
  not_installed: 'La herramienta del proveedor no está instalada.',
  auth: 'La autenticación ha fallado. Vuelve a conectar la cuenta.',
  auth_expired: 'La sesión ha caducado. Vuelve a conectar la cuenta.',
  expired: 'La sesión ha caducado. Vuelve a conectar la cuenta.',
  unauthorized: 'No autorizado por el proveedor. Revisa la cuenta.',
  blocked: 'El proveedor ha bloqueado la cuenta o la petición.',
  quota_exhausted: 'Se ha agotado la cuota del proveedor. ORION se ha detenido y no probará otra cuenta ni otro proveedor.',
  auth_failed: 'La autenticación ha fallado. Vuelve a conectar la cuenta.',
  offline: 'Sin conexión a internet.',
  http: 'El proveedor ha devuelto un error HTTP.',
  cost_blocked: 'Bloqueado por coste: ORION solo usa modelos gratuitos o incluidos en tu plan y autorizados por ti.',
  protocol: 'Respuesta inesperada del proveedor (error de protocolo).',
  invalid_council: 'El Consejo no es válido: usa como máximo 3 proveedores distintos entre participantes y sintetizador, sin repetir.',
  busy: 'Hay una petición en curso. Espera a que termine o cancélala.',
  missing_memory_key: 'Falta la clave de la memoria de ORION. No se ha borrado nada.',
  loop_detected: 'Petición repetida demasiadas veces: bloqueada para evitar bucles.',
  quota: 'Se ha agotado la cuota del proveedor.',
  rate_limited: 'Demasiadas peticiones. Espera un momento e inténtalo de nuevo.',
  rate_limit: 'Demasiadas peticiones. Espera un momento e inténtalo de nuevo.',
  model_not_authorized: 'Ese modelo no está autorizado. Autorízalo en Configuración > Modelos.',
  model_unavailable: 'El modelo no está disponible en este momento.',
  model_paid: 'Ese modelo es de pago y está bloqueado.',
  network: 'No hay conexión con el proveedor.',
  timeout: 'El proveedor tardó demasiado en responder.',
  no_consent: 'Falta el consentimiento para compartir contexto con ese proveedor.',
  consent: 'Falta el consentimiento para compartir contexto con ese proveedor.',
  limit_exceeded: 'Se ha superado un límite de ORION (ver Configuración > Límites).',
  invalid_request: 'La petición no es válida.',
  cancelled: 'Operación cancelada.',
  incomplete: 'La respuesta quedó incompleta.',
  internal: 'Error interno del backend.',
  unknown: 'Error desconocido.',
};

export function errorMessage(err) {
  const kind = err && err.kind ? String(err.kind) : 'unknown';
  const base = ERRORS[kind] || `Error del proveedor (${kind}).`;
  const detail = err && err.detail ? String(err.detail) : '';
  return detail ? `${base} Detalle: ${detail}` : base;
}

// Normaliza lo que rechaza invoke() (objeto, cadena JSON o texto).
export function normalizeError(e) {
  if (e && typeof e === 'object' && e.kind) return { kind: String(e.kind), detail: e.detail };
  if (typeof e === 'string') {
    try {
      const o = JSON.parse(e);
      if (o && typeof o === 'object' && o.kind) return { kind: String(o.kind), detail: o.detail };
    } catch (_) { /* texto plano */ }
    return { kind: 'unknown', detail: e };
  }
  if (e && e.message) return { kind: 'unknown', detail: String(e.message) };
  return { kind: 'unknown' };
}

// --- Texto -> bloques (sin HTML) ---
export function parseBlocks(text) {
  const src = String(text == null ? '' : text);
  const out = [];
  const lines = src.split('\n');
  let buf = [];
  let code = null;
  const flush = () => { if (buf.length) { out.push({ type: 'text', text: buf.join('\n') }); buf = []; } };
  for (const line of lines) {
    const m = /^\s*```\s*([\w+#.-]*)\s*$/.exec(line);
    if (code === null && m) { flush(); code = { lang: m[1] || '', lines: [] }; continue; }
    if (code !== null && /^\s*```\s*$/.test(line)) {
      out.push({ type: 'code', lang: code.lang, text: code.lines.join('\n') });
      code = null;
      continue;
    }
    if (code !== null) code.lines.push(line); else buf.push(line);
  }
  if (code !== null) out.push({ type: 'code', lang: code.lang, text: code.lines.join('\n') }); // bloque sin cerrar (streaming)
  flush();
  return out;
}

// Divide la síntesis del consejo en Coincidencias / Desacuerdos / Síntesis si trae esos encabezados.
export function splitCouncilSections(text) {
  const names = { coincidencias: 'Coincidencias', desacuerdos: 'Desacuerdos', sintesis: 'Síntesis', 'síntesis': 'Síntesis' };
  const re = /^\s*(?:#{1,6}\s*|\*\*)?\s*(coincidencias|desacuerdos|s[ií]ntesis)\s*:?\s*(?:\*\*)?\s*:?\s*$/i;
  const sections = [];
  let cur = null;
  for (const line of String(text || '').split('\n')) {
    const m = re.exec(line);
    if (m) {
      const key = m[1].toLowerCase().replace('í', 'i');
      cur = { title: names[key] || names[m[1].toLowerCase()] || m[1], lines: [] };
      sections.push(cur);
    } else if (cur) cur.lines.push(line);
  }
  if (!sections.length) return [{ title: 'Síntesis', text: String(text || '') }];
  return sections.map((s) => ({ title: s.title, text: s.lines.join('\n').trim() }));
}

// --- Estado global ---
export const state = {
  backend: false,
  statuses: [],        // última respuesta de hub_status (se mantiene en memoria)
  models: {},          // provider -> [models]
  modelErrors: {},     // provider -> motivo si no se pudo cargar la lista (p. ej. bloqueo)
  probing: false,      // hay una comprobación en curso
  projects: [],
  project: null,
  conversations: [],
  conversation: null,  // objeto
  messages: [],
  consent: { shared: false, providers: {} },
  mode: 'individual',
  provider: null,
  model: null,
  limits: null,
  sphere: 'idle',
  active: null,        // { requestId, mode, ... } mientras se genera
};

export function statusOf(provider) {
  return state.statuses.find((s) => s.provider === provider) || null;
}
