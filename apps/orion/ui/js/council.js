// Consejo ORION: modal de confirmación y vista de resultado.
import { h, openModal, option, buildFormatted, clear } from './render.js';
import { state, PROVIDERS, providerName, isConnected, statusOf, modelDisabledReason, pickDefaultModel, splitCouncilSections, providerProblem, councilProblem } from './state.js';
import { ensureModels } from './models.js';

export const COUNCIL_WARNING = 'El consenso no garantiza la verdad.';

function fillModels(select, models) {
  clear(select);
  for (const m of models) {
    const why = modelDisabledReason(m);
    select.appendChild(option(m.id, why ? `${m.display_name || m.id} (${why})` : (m.display_name || m.id), !!why, false));
  }
  // Valor inicial del cuadro (no sustituye ninguna elección previa del usuario).
  select.value = pickDefaultModel(models) || '';
}

// Pide confirmación y devuelve la config del consejo, o null si se cancela.
// Los proveedores no disponibles se ven marcados y no se pueden elegir; el botón
// de confirmar queda desactivado con el motivo hasta que la selección sea válida.
export function askCouncil() {
  return new Promise(async (resolve) => {
    const lim = state.limits || {};
    const maxP = Math.min(3, lim.max_providers_council || 3);
    const rows = [];
    const list = h('div', { class: 'council-members' });
    const synth = { p: h('select', {}), m: h('select', {}) };
    const reason = h('p', { class: 'note warn' });
    let ui = null;
    let done = false;
    const finish = (v) => { if (!done) { done = true; resolve(v); } };

    const config = () => ({
      members: rows.filter((r) => r.cb.checked).map((r) => ({ provider: r.id, model: r.sel.value })),
      synthesizer: { provider: synth.p.value, model: synth.m.value },
    });
    const check = () => {
      const c = config();
      const why = state.active ? 'Hay una petición en curso.' : councilProblem(c.members, c.synthesizer, maxP, state.statuses, state.models, state.modelErrors);
      reason.textContent = why || ''; reason.hidden = !why;
      if (ui) ui.buttons[1].disabled = !!why;
    };

    for (const p of PROVIDERS) {
      const ok = isConnected(statusOf(p.id));
      const models = ok ? await ensureModels(p.id) : [];
      const cb = h('input', { attrs: { type: 'checkbox', id: `cm-${p.id}` } });
      const sel = h('select', {});
      fillModels(sel, models);
      cb.disabled = !ok || !pickDefaultModel(models);
      const why = providerProblem(statusOf(p.id)) || state.modelErrors[p.id] || '';
      rows.push({ id: p.id, cb, sel });
      list.appendChild(h('label', { class: 'row', attrs: { for: `cm-${p.id}`, title: why } }, cb, h('span', { class: 'grow', text: ok ? p.name : `${p.name} (no disponible)` }), sel));
      cb.addEventListener('change', () => { enforce(); check(); });
      sel.addEventListener('change', check);
      synth.p.appendChild(option(p.id, ok ? p.name : `${p.name} (no disponible)`, !ok));
    }
    const first = PROVIDERS.find((p) => isConnected(statusOf(p.id)));
    synth.p.value = first ? first.id : '';
    const syncSynth = async () => {
      if (!synth.p.value) { clear(synth.m); return; }
      fillModels(synth.m, await ensureModels(synth.p.value));
    };
    synth.p.addEventListener('change', async () => { await syncSynth(); check(); });
    synth.m.addEventListener('change', check);
    await syncSynth();

    const enforce = () => {
      const n = rows.filter((r) => r.cb.checked).length;
      for (const r of rows) {
        if (r.cb.checked) continue;
        const ok = isConnected(statusOf(r.id)) && !!r.sel.value;
        r.cb.disabled = n >= maxP || !ok;
      }
    };

    const body = h('div', {},
      h('p', { class: 'note', text: 'El Consejo envía tu mensaje (y el contexto que hayas permitido) a varios proveedores a la vez y genera una síntesis. Consume cuota de cada uno.' }),
      h('p', { class: 'note', text: `Límites: hasta ${maxP} proveedores distintos entre participantes y sintetizador, ${lim.max_rounds ?? '?'} ronda(s), ${lim.max_output_tokens ?? '?'} tokens de salida por respuesta, ${lim.max_requests_per_minute ?? '?'} peticiones por minuto.` }),
      first ? null : h('p', { class: 'note err', text: 'No hay proveedores disponibles. Pulsa «Comprobar» en la barra superior.' }),
      h('h3', { text: `Participantes (máximo ${maxP})` }), list,
      h('h3', { text: 'Sintetizador' }), h('div', { class: 'row' }, synth.p, synth.m),
      reason,
      h('p', { class: 'note', text: COUNCIL_WARNING }));

    ui = openModal('Consejo ORION', body, [
      { label: 'Cancelar', onClick: (c) => { c(); } },
      {
        label: 'Confirmar y consultar', primary: true, disabled: true, onClick: (c) => {
          const cfg = config();
          if (councilProblem(cfg.members, cfg.synthesizer, maxP, state.statuses, state.models, state.modelErrors)) return;
          finish({ ...cfg, authorized: true });
          c();
        },
      },
    ], { onClose: () => finish(null) });
    check();
  });
}

// Vista viva/persistente del resultado del consejo.
export function createCouncilView() {
  const root = h('div', { class: 'council glass' }, h('h3', { text: 'Consejo ORION' }));
  const members = new Map();
  let synthBox = null;
  const synthWrap = h('div', { class: 'council-synth' });
  root.appendChild(synthWrap);
  root.appendChild(h('p', { class: 'note warn', text: COUNCIL_WARNING }));

  return {
    root,
    member(provider, model, text, failed) {
      const key = `${provider}|${model}`;
      let m = members.get(key);
      if (!m) {
        const body = h('div', { class: 'council-text' });
        const node = h('section', { class: 'council-sec' }, h('h4', { text: `${providerName(provider)} · ${model}` }), body);
        root.insertBefore(node, synthWrap);
        m = { body, text: '' };
        members.set(key, m);
      }
      if (failed) { m.body.textContent = failed; m.body.classList.add('err'); return; }
      m.text += text || '';
      m.body.textContent = m.text;
    },
    synthesis(provider, model, text) {
      if (!synthBox) synthBox = { text: '', provider, model };
      synthBox.text += text || '';
      renderSynthesis(synthWrap, synthBox.text, provider, model);
    },
  };
}

export function renderSynthesis(container, text, provider, model) {
  clear(container);
  container.appendChild(h('h4', { text: `Síntesis (generada por ${providerName(provider)}${model ? ' · ' + model : ''})` }));
  for (const s of splitCouncilSections(text)) {
    const sec = h('section', { class: 'council-sec' }, h('h5', { text: s.title }));
    const b = h('div', { class: 'council-text' });
    b.appendChild(buildFormatted(document, s.text));
    sec.appendChild(b);
    container.appendChild(sec);
  }
}
