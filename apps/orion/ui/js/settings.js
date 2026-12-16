// Configuración: Cuentas, Modelos, Consumo, Personalidad, Límites.
import { h, openModal, clear, toast } from './render.js';
import { api } from './api.js';
import { state, PROVIDERS, providerName, statusBadge, quotaLabel, usedPercent, costLabel, errorMessage, mergeStatuses, isConnected, statusOf, providerProblem } from './state.js';
import { loadModels } from './models.js';

const TABS = [
  ['cuentas', 'Cuentas'], ['modelos', 'Modelos'], ['consumo', 'Consumo'], ['personalidad', 'Personalidad ORION'], ['limites', 'Límites'],
];

export function openSettings(onChange) {
  const content = h('div', { class: 'tab-content' });
  const tabs = h('div', { class: 'tabs', attrs: { role: 'tablist' } });
  const body = h('div', {}, tabs, content);
  let current = 'cuentas';
  const show = async (id) => {
    current = id;
    for (const b of tabs.children) b.setAttribute('aria-selected', String(b.dataset.tab === id));
    clear(content);
    try {
      await VIEWS[id](content, onChange);
    } catch (e) {
      content.appendChild(h('p', { class: 'note err', text: errorMessage(e) }));
    }
  };
  for (const [id, label] of TABS) {
    const b = h('button', { class: 'tab', text: label, attrs: { role: 'tab', 'data-tab': id }, on: { click: () => show(id) } });
    tabs.appendChild(b);
  }
  openModal('Configuración', body, [{ label: 'Cerrar' }], { wide: true, onClose: () => onChange && onChange() });
  show(current);
}

// Sin sondeo salvo que se pida: solo «Comprobar» consulta a los proveedores.
async function ensureStatuses() { if (!state.statuses.length) state.statuses = await api.hubStatus(false); }
async function probeStatus(provider) {
  const r = await api.hubStatus(true, provider);
  state.statuses = provider ? mergeStatuses(state.statuses, r) : r;
  for (const p of provider ? [provider] : PROVIDERS.map((x) => x.id)) await loadModels(p);
}

const DECLARATIONS = {
  'openai-gpt': {
    name: 'gpt_plan_only_confirmed',
    label: 'Confirmo que mi cuenta no tiene créditos comprados: ORION puede usar el plan',
    warning: 'OpenAI indica que el uso puede contar contra el plan o los créditos disponibles; ORION no puede verificarlo por modelo.',
    confirm: 'Vas a declarar que tu cuenta de ChatGPT no tiene créditos comprados. OpenAI indica que el uso puede contar contra el plan o los créditos disponibles; ORION no puede verificarlo por modelo. Si no es cierto, podrías gastar créditos. ¿Confirmas?',
  },
  'google-gemini': {
    name: 'gemini_plan_declared_free',
    label: 'Declaro que uso el plan gratuito',
    warning: 'No verificado; el envío de Gemini sigue bloqueado en esta fase hasta probar agy real.',
    confirm: 'Vas a declarar que tu plan de Gemini es gratuito. ORION no puede verificarlo y el envío de Gemini sigue bloqueado en esta fase hasta probar agy real. ¿Confirmas?',
  },
};

// Interruptor con aviso; al activarlo pide confirmación expresa.
function declarationSwitch(provider, declared, onChanged) {
  const d = DECLARATIONS[provider];
  const cb = h('input', { attrs: { type: 'checkbox', id: `decl-${d.name}` } });
  cb.checked = !!declared[d.name];
  const apply = async (value) => {
    try {
      const r = await api.setDeclaration(d.name, value);
      declared[d.name] = !!r[d.name];
      if (provider === 'openai-gpt') await loadModels(provider); // el coste de los modelos cambia
      onChanged();
    } catch (e) { cb.checked = !value; toast(errorMessage(e), 'err'); }
  };
  cb.addEventListener('change', () => {
    if (!cb.checked) { apply(false); return; }
    cb.checked = false; // no queda activado hasta confirmar
    openModal('Confirmar declaración', h('p', { text: d.confirm }), [
      { label: 'Cancelar' },
      { label: 'Sí, lo confirmo', primary: true, onClick: (close) => { close(); cb.checked = true; apply(true); } },
    ]);
  });
  return h('div', { class: 'decl' },
    h('label', { class: 'row switch-row', attrs: { for: cb.id } }, cb, h('span', { class: 'grow', text: d.label })),
    h('p', { class: 'note warn', text: d.warning }));
}

async function viewCuentas(el, onChange) {
  await ensureStatuses();
  const declared = await api.getDeclarations();
  const reprobe = async (provider) => { try { await probeStatus(provider); } catch (e) { toast(errorMessage(e), 'err'); } render(); };
  const render = () => {
    clear(el);
    el.appendChild(h('div', { class: 'row' },
      h('p', { class: 'note grow', text: 'ORION no consulta a los proveedores al arrancar. Pulsa «Comprobar» para ver su estado.' }),
      h('button', { class: 'btn', text: 'Comprobar todo', on: { click: () => reprobe() } })));
    for (const p of PROVIDERS) {
      const st = state.statuses.find((s) => s.provider === p.id);
      const card = h('div', { class: 'card glass' });
      if (!st) {
        card.appendChild(h('h3', { text: p.name }));
        card.appendChild(h('p', { class: 'note', text: 'El backend no ha devuelto estado para este proveedor.' }));
        el.appendChild(card);
        continue;
      }
      const a = statusBadge(st);
      const info = h('div', { class: 'meta' });
      for (const k of ['account', 'plan', 'hint', 'reason', 'detail']) if (st.auth && st.auth[k]) info.appendChild(h('div', { text: `${LABELS[k]}: ${st.auth[k]}` }));
      if (st.detail) info.appendChild(h('div', { text: /^Ejecutable/.test(st.detail) ? st.detail : `Conexión: ${st.detail}` }));
      const actions = h('div', { class: 'row' });
      const slot = h('div', { class: 'note' });
      const s = st.auth && st.auth.state;
      if (s === 'blocked') card.appendChild(h('p', { class: 'note err', text: providerProblem(st) }));
      if (s === 'connected' || s === 'expired' || s === 'pending') {
        actions.appendChild(h('button', { class: 'btn', text: 'Desconectar', on: { click: async () => { try { await api.disconnect(p.id); await probeStatus(p.id); render(); } catch (e) { toast(errorMessage(e), 'err'); } } } }));
      }
      if (s !== 'connected' && s !== 'not_installed') {
        actions.appendChild(h('button', { class: 'btn primary', text: 'Conectar', on: { click: async () => {
          try {
            const r = await api.connect(p.id);
            clear(slot);
            if (r.kind === 'manual') slot.appendChild(h('pre', { class: 'codeblock' }, h('code', { text: r.instructions || '' })));
            else if (r.kind === 'browser_opened') slot.appendChild(h('span', { text: 'Se ha abierto el navegador para iniciar sesión.' + (r.url ? ' Dirección: ' + r.url : '') }));
            else if (r.kind === 'already_connected') slot.appendChild(h('span', { text: 'Ya estaba conectado.' }));
            await probeStatus(p.id); render();
          } catch (e) { toast(errorMessage(e), 'err'); }
        } } }));
      }
      if (s === 'not_installed') {
        const hint = (st.auth && st.auth.hint) || '';
        const url = /^https?:\/\//.test(hint) ? hint : null;
        card.appendChild(h('p', { class: 'note warn', text: 'No instalado.' + (url ? '' : hint ? ' ' + hint : '') }));
        if (url) card.appendChild(h('a', { class: 'btn', text: 'Ver instalación', attrs: { href: url, target: '_blank', rel: 'noopener noreferrer' } }));
      }
      actions.appendChild(h('button', { class: 'btn ghost', text: 'Comprobar', on: { click: () => reprobe(p.id) } }));
      card.appendChild(h('div', { class: 'row' }, h('h3', { class: 'grow', text: p.name }), h('span', { class: `badge ${a.tone}`, text: a.label })));
      card.appendChild(info);
      card.appendChild(actions);
      card.appendChild(slot);
      if (DECLARATIONS[p.id]) card.appendChild(declarationSwitch(p.id, declared, render));
      el.appendChild(card);
    }
  };
  render();
  void onChange;
}
const LABELS = { account: 'Cuenta', plan: 'Plan', hint: 'Indicación', reason: 'Motivo', detail: 'Detalle' };

async function viewModelos(el) {
  await ensureStatuses();
  for (const p of PROVIDERS) {
    const card = h('div', { class: 'card glass' }, h('h3', { text: p.name }));
    el.appendChild(card);
    // Solo se listan los modelos de proveedores conectados (listarlos puede arrancar su programa).
    const why = providerProblem(statusOf(p.id));
    if (why) { card.appendChild(h('p', { class: 'note warn', text: `${why} (Configuración > Cuentas > Comprobar)` })); continue; }
    const models = await loadModels(p.id);
    if (state.modelErrors[p.id]) { card.appendChild(h('p', { class: 'note err', text: state.modelErrors[p.id] })); continue; }
    if (!models.length) card.appendChild(h('p', { class: 'note', text: 'Sin modelos disponibles.' }));
    for (const m of models) {
      const cb = h('input', { attrs: { type: 'checkbox', id: `au-${p.id}-${m.id}` } });
      cb.checked = !!m.authorized;
      cb.addEventListener('change', async () => {
        try { await api.authorizeModel(p.id, m.id, cb.checked); m.authorized = cb.checked; }
        catch (e) { cb.checked = !cb.checked; toast(errorMessage(e), 'err'); }
      });
      card.appendChild(h('label', { class: 'row model-row', attrs: { for: cb.id } }, cb,
        h('div', { class: 'grow' },
          h('div', { text: m.display_name || m.id }),
          h('div', { class: 'meta', text: `Coste: ${costLabel(m.cost)} · Evidencia: ${m.cost_evidence || 'sin evidencia'}` })),
        m.cost === 'paid' || m.cost === 'unknown' ? h('span', { class: 'badge warn', text: m.cost === 'paid' ? 'De pago (bloqueado)' : 'Desconocido (bloqueado)' }) : null));
    }
  }
}

async function viewConsumo(el) {
  await ensureStatuses();
  for (const p of PROVIDERS) {
    const st = state.statuses.find((s) => s.provider === p.id);
    const card = h('div', { class: 'card glass' });
    el.appendChild(card);
    if (!st) { card.appendChild(h('h3', { text: p.name })); card.appendChild(h('p', { class: 'note', text: 'Sin datos del backend.' })); continue; }
    const q = st.quota || {};
    card.appendChild(h('div', { class: 'row' }, h('h3', { class: 'grow', text: p.name }), h('span', { class: `badge ${q.source === 'official' ? 'ok' : q.source === 'local_estimate' ? 'warn' : 'off'}`, text: quotaLabel(q) })));
    card.appendChild(h('p', { text: q.summary || 'Sin resumen.' }));
    const pct = usedPercent(q);
    if (pct !== null) {
      const fill = h('div', { class: 'bar-fill' });
      fill.style.transform = `scaleX(${pct / 100})`;
      card.appendChild(h('div', { class: `bar ${q.exhausted ? 'exhausted' : ''}`, attrs: { role: 'progressbar', 'aria-valuenow': Math.round(pct), 'aria-valuemin': 0, 'aria-valuemax': 100 } }, fill));
      card.appendChild(h('div', { class: 'meta', text: `${Math.round(pct)} % usado` }));
    }
    if (q.resets_at) card.appendChild(h('div', { class: 'meta', text: `Se renueva: ${fmtDate(q.resets_at)}` }));
    if (q.exhausted) card.appendChild(h('p', { class: 'note err', text: 'Cuota agotada.' }));
    if (isConnected(st)) {
      card.appendChild(h('button', { class: 'btn ghost small', text: 'Actualizar cuota', on: { click: async () => {
        try { st.quota = await api.refreshQuota(p.id); el.replaceChildren(); await viewConsumo(el); } catch (e) { toast(errorMessage(e), 'err'); }
      } } }));
    } else card.appendChild(h('p', { class: 'note', text: st.probed === false ? 'Sin comprobar. Usa «Comprobar» en Cuentas.' : 'Sin cuota disponible: proveedor no conectado.' }));
  }
}

function fmtDate(v) {
  const d = new Date(v);
  return isNaN(d) ? String(v) : d.toLocaleString('es-ES');
}

async function viewPersonalidad(el) {
  const p = await api.getPersonality();
  const ta = h('textarea', { class: 'persona', attrs: { rows: 12, 'aria-label': 'Personalidad de ORION' } });
  ta.value = p.text || '';
  const tag = h('p', { class: 'note', text: p.isDefault ? 'Se está usando la personalidad por defecto.' : 'Personalidad personalizada.' });
  el.appendChild(tag);
  el.appendChild(ta);
  el.appendChild(h('div', { class: 'row' },
    h('button', { class: 'btn primary', text: 'Guardar', on: { click: async () => { try { await api.savePersonality(ta.value); tag.textContent = 'Personalidad guardada.'; } catch (e) { toast(errorMessage(e), 'err'); } } } }),
    h('button', { class: 'btn', text: 'Restaurar por defecto', on: { click: async () => { try { await api.resetPersonality(); const n = await api.getPersonality(); ta.value = n.text || ''; tag.textContent = 'Restaurada la personalidad por defecto.'; } catch (e) { toast(errorMessage(e), 'err'); } } } })));
}

async function viewLimites(el) {
  const l = await api.getLimits();
  state.limits = l;
  const rows = [
    ['Peticiones por minuto', l.max_requests_per_minute], ['Concurrencia máxima', l.max_concurrency],
    ['Proveedores en el Consejo', l.max_providers_council], ['Tokens de salida máximos', l.max_output_tokens],
    ['Caracteres de contexto máximos', l.max_context_chars], ['Rondas máximas', l.max_rounds],
  ];
  el.appendChild(h('p', { class: 'note', text: 'Solo lectura.' }));
  for (const [k, v] of rows) el.appendChild(h('div', { class: 'row kv' }, h('span', { class: 'grow', text: k }), h('span', { class: 'mono', text: String(v) })));
}

const VIEWS = { cuentas: viewCuentas, modelos: viewModelos, consumo: viewConsumo, personalidad: viewPersonalidad, limites: viewLimites };
void providerName;
