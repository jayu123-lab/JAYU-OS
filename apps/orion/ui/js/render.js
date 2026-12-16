// Render seguro: el texto del modelo SOLO entra como nodos de texto.
import { parseBlocks } from './state.js';

// Fábrica de nodos. `doc` se inyecta para poder probar con un DOM falso.
export function buildFormatted(doc, text) {
  const frag = doc.createDocumentFragment();
  for (const b of parseBlocks(text)) {
    if (b.type === 'code') {
      const pre = doc.createElement('pre');
      pre.className = 'codeblock';
      if (b.lang) pre.setAttribute('data-lang', b.lang);
      const code = doc.createElement('code');
      code.appendChild(doc.createTextNode(b.text));
      pre.appendChild(code);
      frag.appendChild(pre);
    } else {
      const p = doc.createElement('div');
      p.className = 'para';
      p.appendChild(doc.createTextNode(b.text));
      frag.appendChild(p);
    }
  }
  return frag;
}

// Ayudante: h('div', {class:'x', text:'..', on:{click:fn}, attrs:{role:'x'}}, ...hijos)
export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  const p = props || {};
  if (p.class) el.className = p.class;
  if (p.text != null) el.textContent = String(p.text);
  if (p.attrs) for (const k of Object.keys(p.attrs)) el.setAttribute(k, String(p.attrs[k]));
  if (p.on) for (const k of Object.keys(p.on)) el.addEventListener(k, p.on[k]);
  for (const k of kids.flat()) if (k != null && k !== false) el.appendChild(typeof k === 'string' ? document.createTextNode(k) : k);
  return el;
}

export function clear(el) { while (el.firstChild) el.removeChild(el.firstChild); }

export function chip(provider, model) {
  return h('span', { class: 'chip', text: `${provider} · ${model}` });
}

const STATUS_TEXT = { incomplete: 'incompleta', cancelled: 'cancelada' };

export function messageNode(m, providerLabel, extra) {
  const isUser = m.role === 'user';
  const bubble = h('div', { class: `bubble ${isUser ? 'user' : 'assistant'}` });
  if (!isUser) {
    const head = h('div', { class: 'bubble-head' });
    if (m.provider) head.appendChild(chip(providerLabel(m.provider), m.model || '?'));
    if (m.origin && /council|review|cross/.test(String(m.origin))) head.appendChild(h('span', { class: 'tag', text: originText(m.origin) }));
    if (STATUS_TEXT[m.status]) head.appendChild(h('span', { class: `tag warn`, text: STATUS_TEXT[m.status] }));
    if (m.flagged) head.appendChild(h('span', { class: 'tag err', text: 'marcada' }));
    bubble.appendChild(head);
  }
  const body = h('div', { class: 'bubble-body' });
  body.appendChild(buildFormatted(document, m.content));
  bubble.appendChild(body);
  if (extra) bubble.appendChild(extra);
  return bubble;
}

function originText(o) {
  if (/council_synthesis/.test(o)) return 'síntesis';
  if (/council/.test(o)) return 'consejo';
  return 'revisión';
}

// --- Avisos y modales ---
export function toast(text, tone) {
  const box = document.getElementById('toasts');
  const t = h('div', { class: `toast ${tone || ''}`, text });
  box.appendChild(t);
  setTimeout(() => t.remove(), 6000); // temporizador de un solo uso, no permanente
}

export function openModal(title, body, actions, opts) {
  const root = document.getElementById('modal-root');
  const prev = document.activeElement;
  const close = () => {
    document.removeEventListener('keydown', onKey);
    overlay.remove();
    if (prev && prev.focus) prev.focus();
    if (opts && opts.onClose) opts.onClose();
  };
  const onKey = (e) => { if (e.key === 'Escape') close(); };
  const foot = h('div', { class: 'modal-foot' });
  const buttons = [];
  for (const a of actions || []) {
    const btn = h('button', { class: `btn ${a.primary ? 'primary' : ''} ${a.danger ? 'danger' : ''}`, text: a.label, on: { click: () => { if (btn.disabled) return; if (a.onClick) a.onClick(close); else close(); } } });
    btn.disabled = !!a.disabled;
    buttons.push(btn);
    foot.appendChild(btn);
  }
  const modal = h('div', { class: `modal glass ${opts && opts.wide ? 'wide' : ''}`, attrs: { role: 'dialog', 'aria-modal': 'true', 'aria-label': title } },
    h('div', { class: 'modal-head' }, h('h2', { text: title }), h('button', { class: 'icon-btn', text: '✕', attrs: { 'aria-label': 'Cerrar' }, on: { click: close } })),
    h('div', { class: 'modal-body' }, body),
    (actions && actions.length) ? foot : null);
  const overlay = h('div', { class: 'overlay' }, modal);
  overlay.addEventListener('mousedown', (e) => { if (e.target === overlay) close(); });
  document.addEventListener('keydown', onKey);
  root.appendChild(overlay);
  const first = modal.querySelector('button.primary:not(:disabled), select, input, textarea, button');
  if (first) first.focus();
  return { close, modal, buttons };
}

export function option(value, label, disabled, selected) {
  const o = document.createElement('option');
  o.value = value;
  o.textContent = label;
  o.disabled = !!disabled;
  if (selected) o.selected = true;
  return o;
}
