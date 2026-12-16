// Esfera ORION: el estado vive en data-state; las animaciones son CSS (transform/opacity).
import { sphereNext, state } from './state.js';

let root = null;

export function initSphere() {
  root = document.getElementById('sphere');
  setSphere('idle');
}

function setSphere(s) {
  state.sphere = s;
  if (root) root.setAttribute('data-state', s);
  const label = document.getElementById('sphere-label');
  if (label) label.textContent = ({ idle: 'En reposo', processing: 'Procesando', responding: 'Respondiendo', error: 'Error' })[s];
}

export function sphereEvent(kind) {
  const next = sphereNext(state.sphere, kind);
  if (next !== state.sphere) setSphere(next);
  if (kind === 'delta' || kind === 'council_member' || kind === 'council_synthesis') pulse();
}

// Pulso por delta: reinicia la clase para relanzar la animación.
function pulse() {
  const core = document.getElementById('sphere-core');
  if (!core || document.hidden) return;
  core.classList.remove('beat');
  void core.getBoundingClientRect();
  core.classList.add('beat');
}
