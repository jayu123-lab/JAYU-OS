import { api, backendAvailable, onHubEvent, appWindow } from './api.js';
import { state, PROVIDERS, MODES, providerName, statusBadge, isConnected, statusOf, modelDisabledReason, pickDefaultModel, errorMessage, quotaLabel, seatProblem, initialSelection, mergeStatuses } from './state.js';
import { h, clear, messageNode, toast, openModal, option, buildFormatted } from './render.js';
import { initSphere, sphereEvent } from './sphere.js';
import { openSettings } from './settings.js';
import { askCouncil, createCouncilView, renderSynthesis } from './council.js';
import { loadModels, ensureModels } from './models.js';

const $ = (id) => document.getElementById(id);
let live = null; // { bubble, body, text, council }

// ---------- Arranque ----------
async function init() {
  initSphere();
  bindWindow();
  bindStatic();
  document.addEventListener('visibilitychange', applyVisibility);
  applyVisibility();

  state.backend = backendAvailable();
  if (!state.backend) { showBanner('Backend no disponible. ORION necesita ejecutarse dentro de la aplicación.'); renderAll(); return; }
  await onHubEvent(onHubEvt);
  await guard(async () => {
    state.limits = await api.getLimits();
    // Sin sondeo: no se lanza codex/opencode/agy hasta que el usuario pulse «Comprobar».
    await refreshStatus(false);
    state.projects = await api.listProjects();
    if (state.projects.length) await selectProject(state.projects[0].id);
  });
  renderAll();
}

function applyVisibility() { document.documentElement.toggleAttribute('data-paused', document.hidden); }
function showBanner(text) { const b = $('banner'); b.textContent = text; b.hidden = !text; }

async function guard(fn) {
  try { return await fn(); } catch (e) { toast(errorMessage(e), 'err'); sphereEvent('error'); return undefined; }
}

function bindWindow() {
  const w = () => appWindow();
  $('win-min').addEventListener('click', () => w() && w().minimize());
  $('win-max').addEventListener('click', () => w() && w().toggleMaximize());
  $('win-close').addEventListener('click', () => w() && w().close());
}

function bindStatic() {
  const modeSel = $('mode-select');
  for (const m of MODES) modeSel.appendChild(option(m.id, m.name));
  modeSel.addEventListener('change', () => { state.mode = modeSel.value; renderMessages(); renderTop(); });
  // Elegir proveedor o modelo es siempre una acción expresa del usuario; ORION nunca lo cambia solo.
  $('provider-select').addEventListener('change', (e) => guard(async () => {
    state.provider = e.target.value;
    state.model = pickDefaultModel(await ensureModels(state.provider));
    renderTop();
  }));
  $('model-select').addEventListener('change', (e) => { state.model = e.target.value; renderTop(); });
  $('probe-all').addEventListener('click', () => guard(async () => { await probe(); renderTop(); }));
  $('project-select').addEventListener('change', (e) => guard(async () => { await selectProject(e.target.value); renderAll(); }));
  $('project-new').addEventListener('click', newProject);
  $('conv-new').addEventListener('click', () => guard(newConversation));
  $('open-settings').addEventListener('click', () => openSettings(() => { renderTop(); }));
  $('toggle-context').addEventListener('click', () => {
    const l = $('layout'); const collapsed = l.classList.toggle('ctx-collapsed');
    $('toggle-context').setAttribute('aria-expanded', String(!collapsed));
  });
  $('composer').addEventListener('submit', (e) => { e.preventDefault(); if (state.active) cancel(); else send(); });
  $('input').addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); if (!state.active) send(); }
  });
  $('share-toggle').addEventListener('change', (e) => guard(async () => {
    const c = state.conversation; if (!c) { e.target.checked = false; return; }
    await api.setSharing(c.id, e.target.checked);
    state.consent = await api.getConsent(c.id); renderContext();
  }));
}

// ---------- Datos ----------
// probe=false: lee el estado sin lanzar nada. probe=true: consulta a todos o solo a `provider`.
async function refreshStatus(probeNow, provider) {
  const r = await api.hubStatus(!!probeNow, provider);
  state.statuses = provider ? mergeStatuses(state.statuses, r) : r;
  for (const p of provider ? [provider] : PROVIDERS.map((x) => x.id)) await loadModels(p); // solo si está conectado
  // Primera elección solo si aún no hay ninguna; después, nunca se sustituye.
  const first = initialSelection(state.statuses, state.models, { provider: state.provider });
  if (first) { state.provider = first.provider; state.model = first.model; }
}

async function probe(provider) {
  if (state.probing) return;
  state.probing = true; renderProbe();
  try { await refreshStatus(true, provider); } finally { state.probing = false; renderProbe(); }
}

function renderProbe() {
  const b = $('probe-all'); b.disabled = state.probing; b.textContent = state.probing ? 'Comprobando…' : 'Comprobar';
}

async function selectProject(id) {
  state.project = id;
  state.conversations = await api.listConversations(id);
  if (state.conversations.length) await selectConversation(state.conversations[0]);
  else { state.conversation = null; state.messages = []; state.consent = { shared: false, providers: {} }; }
}

async function selectConversation(c) {
  state.conversation = c;
  state.messages = await api.getMessages(c.id);
  state.consent = await api.getConsent(c.id);
}

async function newProject() {
  const input = h('input', { attrs: { type: 'text', maxlength: 80, 'aria-label': 'Nombre del proyecto' } });
  openModal('Nuevo proyecto', h('div', {}, h('label', { text: 'Nombre' }), input), [
    { label: 'Cancelar' },
    { label: 'Crear', primary: true, onClick: (close) => guard(async () => {
      const name = input.value.trim(); if (!name) return;
      const p = await api.createProject(name);
      state.projects = await api.listProjects();
      await selectProject(p.id); close(); renderAll();
    }) },
  ]);
}

async function newConversation() {
  if (!state.project) { toast('Crea o elige primero un proyecto.', 'err'); return; }
  const c = await api.createConversation(state.project, 'Nueva conversación');
  state.conversations = await api.listConversations(state.project);
  await selectConversation(state.conversations.find((x) => x.id === c.id) || c);
  renderAll();
}

// ---------- Render ----------
function renderAll() { renderSidebar(); renderTop(); renderMessages(); renderContext(); renderComposer(); }

function renderSidebar() {
  const ps = $('project-select'); clear(ps);
  if (!state.projects.length) ps.appendChild(option('', 'Sin proyectos', true, true));
  for (const p of state.projects) ps.appendChild(option(p.id, p.name, false, p.id === state.project));
  const list = $('conv-list'); clear(list);
  if (!state.conversations.length) list.appendChild(h('li', { class: 'empty', text: 'Sin conversaciones' }));
  for (const c of state.conversations) {
    const active = state.conversation && state.conversation.id === c.id;
    list.appendChild(h('li', {}, h('button', { class: `conv ${active ? 'active' : ''}`, text: c.title || 'Sin título', on: { click: () => guard(async () => { if (state.active) return; await selectConversation(c); renderAll(); }) } })));
  }
}

function renderTop() {
  $('mode-select').value = state.mode;
  const ps = $('provider-select'); clear(ps);
  const known = PROVIDERS.some((p) => p.id === state.provider);
  if (!known) ps.appendChild(option('', 'Elige un proveedor', true, true));
  for (const p of PROVIDERS) {
    const st = statusOf(p.id); const a = statusBadge(st);
    const ok = isConnected(st); const chosen = p.id === state.provider;
    // El elegido se queda aunque deje de estar disponible; solo se marca.
    const o = option(p.id, `${p.name} · ${chosen && !ok ? 'no disponible (' + a.label.toLowerCase() + ')' : a.label}`, !ok && !chosen, chosen);
    if (!ok) o.classList.add('unavailable');
    ps.appendChild(o);
  }
  ps.value = known ? state.provider : '';
  const st = statusOf(state.provider); const a = statusBadge(st);
  const dot = $('provider-dot'); dot.className = `dot ${st ? a.tone : 'off'}`;
  dot.title = st ? `${a.label}${st.detail ? ' — ' + st.detail : ''}${st.quota ? ' — ' + quotaLabel(st.quota) + ': ' + st.quota.summary : ''}` : 'Sin datos del backend';
  const ms = $('model-select'); clear(ms);
  const models = state.models[state.provider] || [];
  const listed = models.some((m) => m.id === state.model);
  if (state.model && !listed) ms.appendChild(option(state.model, `${state.model} (no disponible)`, true, true));
  else if (!models.length) ms.appendChild(option('', 'Sin modelos', true, true));
  for (const m of models) {
    const why = modelDisabledReason(m);
    ms.appendChild(option(m.id, why ? `${m.display_name || m.id} (${why})` : (m.display_name || m.id), !!why && m.id !== state.model, m.id === state.model));
  }
  if (state.model) ms.value = state.model;
  $('active-provider').textContent = state.mode === 'council' ? 'Consejo' : `${providerName(state.provider)} · ${state.model || '—'}`;
  renderProbe();
  renderComposer();
}

function renderMessages() {
  const box = $('messages'); clear(box); live = null;
  if (!state.conversation) { box.appendChild(h('p', { class: 'note center-note', text: state.backend ? 'Crea o elige una conversación para empezar.' : '' })); return; }
  for (const m of state.messages) {
    if (m.origin === 'council_synthesis') {
      const wrap = h('div', { class: 'council glass' });
      renderSynthesis(wrap, m.content, m.provider, m.model);
      wrap.appendChild(h('p', { class: 'note warn', text: 'El consenso no garantiza la verdad.' }));
      box.appendChild(wrap);
      continue;
    }
    let extra = null;
    if (m.role !== 'user' && m.provider && state.mode === 'cross_review' && m.status !== 'cancelled' && !/review|council/.test(String(m.origin || ''))) {
      extra = h('button', { class: 'btn ghost small', text: 'Pedir revisión', on: { click: () => askReview(m) } });
    }
    box.appendChild(messageNode(m, providerName, extra));
  }
  box.scrollTop = box.scrollHeight;
}

function renderContext() {
  const c = state.conversation;
  $('share-toggle').checked = !!(c && state.consent.shared);
  $('share-toggle').disabled = !c;
  const list = $('consent-list'); clear(list);
  for (const p of PROVIDERS) {
    const cb = h('input', { attrs: { type: 'checkbox', id: `consent-${p.id}` } });
    cb.checked = !!(state.consent.providers && state.consent.providers[p.id]);
    cb.disabled = !c || !state.consent.shared;
    cb.addEventListener('change', () => guard(async () => { await api.setConsent(c.id, p.id, cb.checked); state.consent = await api.getConsent(c.id); renderContext(); }));
    list.appendChild(h('label', { class: 'row', attrs: { for: cb.id } }, cb, h('span', { text: p.name })));
  }
  $('consent-note').textContent = !c ? '' : state.consent.shared
    ? 'Se enviará el historial de esta conversación solo a los proveedores marcados.'
    : 'No se envía contexto previo: cada proveedor solo recibe tu mensaje actual.';
}

// Motivo por el que ahora no se puede enviar, o null. El Consejo elige su gente en su propio cuadro.
function sendProblem() {
  if (state.mode === 'council') return null;
  return seatProblem(state.provider, state.model, state.statuses, state.models, state.modelErrors);
}

function renderComposer() {
  const b = $('send'); const busy = !!state.active;
  b.textContent = busy ? 'Cancelar' : 'Enviar';
  b.classList.toggle('danger', busy);
  b.classList.toggle('primary', !busy);
  const why = busy ? null : sendProblem();
  b.disabled = !!why;
  const note = $('send-reason'); note.hidden = !why; note.textContent = why || '';
  $('input').disabled = false;
}

// ---------- Envío ----------
async function send() {
  const text = $('input').value.trim();
  if (!text || state.active) return;
  if (!state.backend) { toast('Backend no disponible.', 'err'); return; }
  if (!state.conversation) { toast('Elige o crea una conversación.', 'err'); return; }
  // La revisión cruzada se pide con el botón de cada respuesta; escribir en ese modo es un envío individual.
  const payload = { conversation: state.conversation.id, text, mode: state.mode === 'council' ? 'council' : 'individual' };
  if (state.mode === 'council') {
    const cfg = await askCouncil();
    if (!cfg) return;
    payload.council = cfg;
  } else {
    const why = sendProblem();
    if (why) { toast(why, 'err'); return; }
    payload.provider = state.provider; payload.model = state.model;
  }
  await dispatch(payload, text);
}

async function dispatch(payload, userText) {
  $('input').value = '';
  const used = new Set();
  if (payload.council) { for (const m of payload.council.members) used.add(m.provider); used.add(payload.council.synthesizer.provider); }
  else { if (payload.provider) used.add(payload.provider); if (payload.reviewer) used.add(payload.reviewer.provider); }
  state.active = { requestId: null, mode: payload.mode, members: new Set((payload.council ? payload.council.members : []).map((m) => m.provider)), used };
  const box = $('messages');
  if (userText) box.appendChild(messageNode({ role: 'user', content: userText }, providerName));
  startLive(payload);
  sphereEvent('send'); renderComposer();
  try {
    const r = await api.send(payload);
    if (state.active && !state.active.requestId) state.active.requestId = r.requestId;
  } catch (e) {
    toast(errorMessage(e), 'err'); sphereEvent('error'); finishRequest(false);
  }
}

function startLive(payload) {
  const box = $('messages');
  if (payload.mode === 'council') {
    const view = createCouncilView();
    box.appendChild(view.root);
    live = { council: view };
  } else {
    const body = h('div', { class: 'bubble-body streaming' });
    const head = h('div', { class: 'bubble-head' });
    const bubble = h('div', { class: 'bubble assistant' }, head, body);
    const tn = document.createTextNode('');
    body.appendChild(tn);
    box.appendChild(bubble);
    live = { bubble, head, body, tn, text: '' };
  }
  box.scrollTop = box.scrollHeight;
}

async function cancel() {
  const a = state.active; if (!a) return;
  if (!a.requestId) { toast('Aún no hay petición que cancelar.', 'err'); return; }
  try { await api.cancel(a.requestId); } catch (e) { toast(errorMessage(e), 'err'); }
}

function askReview(m) {
  const sel = h('select', { attrs: { 'aria-label': 'Revisor' } });
  const msel = h('select', { attrs: { 'aria-label': 'Modelo revisor' } });
  const reason = h('p', { class: 'note warn' });
  let ui = null;
  const check = () => {
    const why = state.active ? 'Hay una petición en curso.' : seatProblem(sel.value, msel.value, state.statuses, state.models, state.modelErrors);
    reason.textContent = why || ''; reason.hidden = !why;
    if (ui) ui.buttons[1].disabled = !!why;
  };
  const fill = async () => {
    clear(msel);
    if (sel.value) await ensureModels(sel.value);
    for (const x of state.models[sel.value] || []) { const why = modelDisabledReason(x); msel.appendChild(option(x.id, why ? `${x.display_name || x.id} (${why})` : (x.display_name || x.id), !!why)); }
    msel.value = pickDefaultModel(state.models[sel.value]) || '';
    check();
  };
  for (const p of PROVIDERS) { const ok = isConnected(statusOf(p.id)); sel.appendChild(option(p.id, ok ? p.name : `${p.name} (no disponible)`, !ok)); }
  // Valor inicial del cuadro: el proveedor actual si está disponible, si no el primero conectado.
  const start = isConnected(statusOf(state.provider)) ? state.provider : (PROVIDERS.find((p) => isConnected(statusOf(p.id))) || {}).id;
  sel.value = start || '';
  sel.addEventListener('change', fill); msel.addEventListener('change', check);
  ui = openModal('Pedir revisión', h('div', {},
    h('p', { class: 'note', text: `Se enviará esta respuesta (${providerName(m.provider)} · ${m.model || '?'}) al revisor elegido. Solo ocurre si lo pides.` }),
    h('label', { text: 'Revisor' }), sel, h('label', { text: 'Modelo' }), msel, reason), [
    { label: 'Cancelar' },
    { label: 'Pedir revisión', primary: true, disabled: true, onClick: (close) => {
      if (state.active || seatProblem(sel.value, msel.value, state.statuses, state.models, state.modelErrors)) return;
      close();
      dispatch({ conversation: state.conversation.id, text: 'Revisa la respuesta indicada.', mode: 'cross_review', provider: m.provider, model: m.model, messageId: m.id, reviewer: { provider: sel.value, model: msel.value } }, '');
    } },
  ]);
  fill();
}

// ---------- Eventos del backend ----------
function onHubEvt(ev) {
  const a = state.active;
  if (!a) return;
  if (!a.requestId) a.requestId = ev.requestId;
  if (a.requestId !== ev.requestId) return;
  sphereEvent(ev.kind);
  switch (ev.kind) {
    case 'started':
      if (live && live.head) { clear(live.head); live.head.appendChild(h('span', { class: 'chip', text: `${providerName(ev.provider)} · ${ev.model || '?'}` })); }
      break;
    case 'delta':
      if (live && live.tn) { live.text += ev.text || ''; live.tn.nodeValue = live.text; keepBottom(); }
      break;
    case 'council_member':
      if (live && live.council) { live.council.member(ev.provider, ev.model, ev.text); keepBottom(); }
      break;
    case 'council_synthesis':
      if (live && live.council) { live.council.synthesis(ev.provider, ev.model, ev.text); keepBottom(); }
      break;
    case 'usage':
      if (live && live.bubble && ev.usage) {
        const u = ev.usage; const src = u.source === 'official' ? 'oficial' : 'estimado';
        live.bubble.appendChild(h('div', { class: 'meta', text: `Tokens: ${u.input_tokens ?? '?'} entrada · ${u.output_tokens ?? '?'} salida (${src})` }));
      }
      break;
    case 'error':
      if (a.mode === 'council' && ev.provider && a.members.has(ev.provider) && live && live.council) {
        live.council.member(ev.provider, ev.model, '', errorMessage(ev.error));
        toast(`${providerName(ev.provider)}: ${errorMessage(ev.error)}`, 'err');
        // Si el backend marca el error como final, 'done' o 'cancelled' no llegarán: el usuario puede cancelar.
        sphereEvent('council_member');
      } else { toast(errorMessage(ev.error), 'err'); finishRequest(true); }
      break;
    case 'done': finishRequest(false); break;
    case 'cancelled': toast('Generación cancelada.'); finishRequest(false); break;
    default: break;
  }
}

function keepBottom() { const b = $('messages'); b.scrollTop = b.scrollHeight; }

async function finishRequest(failed) {
  const used = state.active && state.active.used ? [...state.active.used] : [];
  state.active = null; live = null; renderComposer();
  const c = state.conversation;
  if (c) { try { state.messages = await api.getMessages(c.id); } catch (e) { toast(errorMessage(e), 'err'); } }
  renderMessages();
  renderTop();
  if (!failed) sphereEvent('done');
  // Tras terminar, se consulta SOLO a los proveedores usados (no a todos).
  guard(async () => { for (const p of used) await refreshStatus(true, p); renderTop(); });
}

init();
void buildFormatted;
