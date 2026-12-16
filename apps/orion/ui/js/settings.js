// Configuración: Cuentas, Modelos, Consumo, Personalidad, Límites.
import { h, openModal, clear, toast } from './render.js';
import { api } from './api.js';
import { state, PROVIDERS, providerName, authInfo, quotaLabel, usedPercent, costLabel, errorMessage } from './state.js';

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

async function refreshStatus() { state.statuses = await api.hubStatus(); }

async function viewCuentas(el, onChange) {
  await refreshStatus();
  const render = () => {
    clear(el);
    for (const p of PROVIDERS) {
      const st = state.statuses.find((s) => s.provider === p.id);
      const card = h('div', { class: 'card glass' });
      if (!st) {
        card.appendChild(h('h3', { text: p.name }));
        card.appendChild(h('p', { class: 'note', text: 'El backend no ha devuelto estado para este proveedor.' }));
        el.appendChild(card);
        continue;
      }
      const a = authInfo(st.auth && st.auth.state);
      const info = h('div', { class: 'meta' });
      for (const k of ['account', 'plan', 'hint', 'reason', 'detail']) if (st.auth && st.auth[k]) info.appendChild(h('div', { text: `${LABELS[k]}: ${st.auth[k]}` }));
      if (st.detail) info.appendChild(h('div', { text: `Conexión: ${st.detail}` }));
      const actions = h('div', { class: 'row' });
      const slot = h('div', { class: 'note' });
      const s = st.auth && st.auth.state;
      if (s === 'connected' || s === 'expired' || s === 'pending') {
        actions.appendChild(h('button', { class: 'btn', text: 'Desconectar', on: { click: async () => { try { await api.disconnect(p.id); await refreshStatus(); render(); } catch (e) { toast(errorMessage(e), 'err'); } } } }));
      }
      if (s !== 'connected' && s !== 'not_installed') {
        actions.appendChild(h('button', { class: 'btn primary', text: 'Conectar', on: { click: async () => {
          try {
            const r = await api.connect(p.id);
            clear(slot);
            if (r.kind === 'manual') slot.appendChild(h('pre', { class: 'codeblock' }, h('code', { text: r.instructions || '' })));
            else if (r.kind === 'browser_opened') slot.appendChild(h('span', { text: 'Se ha abierto el navegador para iniciar sesión.' + (r.url ? ' Dirección: ' + r.url : '') }));
            else if (r.kind === 'already_connected') slot.appendChild(h('span', { text: 'Ya estaba conectado.' }));
            await refreshStatus();
            // Se vuelve a pintar tras unos segundos solo si el usuario pulsa Actualizar (sin sondeo).
          } catch (e) { toast(errorMessage(e), 'err'); }
        } } }));
      }
      if (s === 'not_installed') {
        const hint = (st.auth && st.auth.hint) || '';
        const url = /^https?:\/\//.test(hint) ? hint : null;
        card.appendChild(h('p', { class: 'note warn', text: 'No instalado.' + (url ? '' : hint ? ' ' + hint : '') }));
        if (url) card.appendChild(h('a', { class: 'btn', text: 'Ver instalación', attrs: { href: url, target: '_blank', rel: 'noopener noreferrer' } }));
      }
      actions.appendChild(h('button', { class: 'btn ghost', text: 'Actualizar', on: { click: async () => { try { await refreshStatus(); render(); } catch (e) { toast(errorMessage(e), 'err'); } } } }));
      card.appendChild(h('div', { class: 'row' }, h('h3', { class: 'grow', text: p.name }), h('span', { class: `badge ${a.tone}`, text: a.label })));
      card.appendChild(info);
      card.appendChild(actions);
      card.appendChild(slot);
      el.appendChild(card);
    }
  };
  render();
  void onChange;
}
const LABELS = { account: 'Cuenta', plan: 'Plan', hint: 'Indicación', reason: 'Motivo', detail: 'Detalle' };

async function viewModelos(el) {
  await refreshStatus();
  for (const p of PROVIDERS) {
    const card = h('div', { class: 'card glass' }, h('h3', { text: p.name }));
    el.appendChild(card);
    let models;
    try { models = await api.models(p.id); state.models[p.id] = models; } catch (e) { card.appendChild(h('p', { class: 'note err', text: errorMessage(e) })); continue; }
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
  await refreshStatus();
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
