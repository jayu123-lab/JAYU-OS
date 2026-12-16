// Envoltorio del backend Tauri. Sin datos simulados: si no hay Tauri, todo falla con claridad.
import { normalizeError } from './state.js';

const T = () => (typeof window !== 'undefined' ? window.__TAURI__ : undefined);

export function backendAvailable() {
  const t = T();
  return !!(t && t.core && typeof t.core.invoke === 'function');
}

export async function call(cmd, args) {
  if (!backendAvailable()) throw { kind: 'internal', detail: 'Backend no disponible' };
  try {
    return await T().core.invoke(cmd, args || {});
  } catch (e) {
    throw normalizeError(e);
  }
}

export async function onHubEvent(cb) {
  const t = T();
  if (!t || !t.event || typeof t.event.listen !== 'function') return null;
  return t.event.listen('hub-event', (e) => cb(e.payload));
}

export function appWindow() {
  const t = T();
  return t && t.window && t.window.getCurrentWindow ? t.window.getCurrentWindow() : null;
}

export const api = {
  // probe:false no lanza nada (estado sin comprobar); probe:true consulta (a todos o solo a `provider`).
  hubStatus: (probe = false, provider) => call('hub_status', provider ? { probe, provider } : { probe }),
  refreshQuota: (provider) => call('hub_refresh_quota', { provider }),
  getDeclarations: () => call('get_declarations'),
  setDeclaration: (name, value) => call('set_declaration', { name, value }),
  connect: (provider) => call('hub_connect', { provider }),
  disconnect: (provider) => call('hub_disconnect', { provider }),
  models: (provider) => call('hub_models', { provider }),
  authorizeModel: (provider, model, allowed) => call('hub_authorize_model', { provider, model, allowed }),
  listProjects: () => call('list_projects'),
  createProject: (name) => call('create_project', { name }),
  listConversations: (project) => call('list_conversations', { project }),
  createConversation: (project, title) => call('create_conversation', { project, title }),
  getMessages: (conversation) => call('get_messages', { conversation }),
  getConsent: (conversation) => call('get_consent', { conversation }),
  setSharing: (conversation, shared) => call('set_sharing', { conversation, shared }),
  setConsent: (conversation, provider, allowed) => call('set_consent', { conversation, provider, allowed }),
  send: (payload) => call('send_message', payload),
  cancel: (requestId) => call('cancel_request', { requestId }),
  getPersonality: () => call('get_personality'),
  savePersonality: (text) => call('save_personality', { text }),
  resetPersonality: () => call('reset_personality'),
  getLimits: () => call('get_limits'),
};
