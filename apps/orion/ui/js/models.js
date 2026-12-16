// Carga de modelos. Nunca se piden a un proveedor que no esté conectado:
// listar modelos puede arrancar su programa, y eso solo ocurre tras «Comprobar».
import { api } from './api.js';
import { state, isConnected, statusOf, errorMessage } from './state.js';

// Siempre vuelve a pedir la lista (si el proveedor está conectado). Guarda el
// motivo si falla (p. ej. un bloqueo del backend) en vez de sustituir nada.
export async function loadModels(provider) {
  if (!isConnected(statusOf(provider))) return state.models[provider] || [];
  try {
    state.models[provider] = await api.models(provider);
    delete state.modelErrors[provider];
  } catch (e) {
    state.modelErrors[provider] = errorMessage(e);
  }
  return state.models[provider] || [];
}

// Usa la lista ya cargada; solo la pide si falta.
export async function ensureModels(provider) {
  if (state.models[provider] || state.modelErrors[provider]) return state.models[provider] || [];
  return loadModels(provider);
}
