// Consejo ORION: modal de confirmación y vista de resultado.
import { h, openModal, option, buildFormatted, clear } from './render.js';
import { state, PROVIDERS, providerName, isConnected, statusOf, modelDisabledReason, pickDefaultModel, splitCouncilSections } from './state.js';
import { api } from './api.js';

export const COUNCIL_WARNING = 'El consenso no garantiza la verdad.';

async function modelsFor(p) {
  if (!state.models[p]) state.models[p] = await api.models(p);
  return state.models[p];
}

function fillModels(select, models, keep) {
  clear(select);
  for (const m of models) {
    const why = modelDisabledReason(m);
    select.appendChild(option(m.id, why ? `${m.display_name || m.id} (${why})` : (m.display_name || m.id), !!why, false));
  }
  select.value = keep && [...select.options].some((o) => o.value === keep && !o.disabled) ? keep : (pickDefaultModel(models) || '');
}

// Pide confirmación y devuelve la config del consejo, o null si se cancela.
export function askCouncil() {
  return new Promise(async (resolve) => {
    const lim = state.limits || {};
    const maxP = Math.min(3, lim.max_providers_council || 3);
    const connected = PROVIDERS.filter((p) => isConnected(statusOf(p.id)));
    const rows = [];
    const list = h('div', { class: 'council-members' });
    const synth = { p: h('select', {}), m: h('select', {}) };
    let done = false;
    const finish = (v) => { if (!done) { done = true; resolve(v); } };

    for (const p of connected) {
      let models = [];
      try { models = await modelsFor(p.id); } catch (_) { models = []; }
      const cb = h('input', { attrs: { type: 'checkbox', id: `cm-${p.id}` } });
      const sel = h('select', {});
      fillModels(sel, models);
      cb.disabled = !pickDefaultModel(models);
      rows.push({ id: p.id, cb, sel });
      list.appendChild(h('label', { class: 'row', attrs: { for: `cm-${p.id}` } }, cb, h('span', { class: 'grow', text: p.name }), sel));
    }
    for (const p of connected) synth.p.appendChild(option(p.id, p.name));
    const syncSynth = async () => {
      if (!synth.p.value) return;
      fillModels(synth.m, await modelsFor(synth.p.value).catch(() => []));
    };
    synth.p.addEventListener('change', syncSynth);
    await syncSynth();

    const enforce = () => {
      const n = rows.filter((r) => r.cb.checked).length;
      for (const r of rows) if (!r.cb.checked) r.cb.disabled = n >= maxP || !r.sel.value;
    };
    for (const r of rows) r.cb.addEventListener('change', enforce);

    const body = h('div', {},
      h('p', { class: 'note', text: 'El Consejo envía tu mensaje (y el contexto que hayas permitido) a varios proveedores a la vez y genera una síntesis. Consume cuota de cada uno.' }),
      h('p', { class: 'note', text: `Límites: hasta ${maxP} proveedores, ${lim.max_rounds ?? '?'} ronda(s), ${lim.max_output_tokens ?? '?'} tokens de salida por respuesta, ${lim.max_requests_per_minute ?? '?'} peticiones por minuto.` }),
      connected.length ? null : h('p', { class: 'note err', text: 'No hay proveedores conectados.' }),
      h('h3', { text: `Participantes (máximo ${maxP})` }), list,
      h('h3', { text: 'Sintetizador' }), h('div', { class: 'row' }, synth.p, synth.m),
      h('p', { class: 'note', text: COUNCIL_WARNING }));

    const ui = openModal('Consejo ORION', body, [
      { label: 'Cancelar', onClick: (c) => { c(); } },
      {
        label: 'Confirmar y consultar', primary: true, onClick: (c) => {
          const members = rows.filter((r) => r.cb.checked && r.sel.value).map((r) => ({ provider: r.id, model: r.sel.value }));
          if (!members.length || !synth.p.value || !synth.m.value) return;
          finish({ members, synthesizer: { provider: synth.p.value, model: synth.m.value }, authorized: true });
          c();
        },
      },
    ], { onClose: () => finish(null) });
    void ui;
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
