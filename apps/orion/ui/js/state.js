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
  statuses: [],        // hub_status
  models: {},          // provider -> [models]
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
