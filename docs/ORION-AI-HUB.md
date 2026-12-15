# ORION AI HUB — diseño de arquitectura (no implementado)

Estado: **diseño**. No hay código de proveedores de IA en esta versión. Este documento fija las interfaces para que cada proveedor se añada como módulo sin reconstruir JAYU OS.

## 1. Principios

1. **Coste adicional cero por defecto.** Solo se usan cuotas gratuitas, suscripciones que el usuario ya tiene y modelos locales. Activar cualquier servicio de pago exige una autorización expresa en la interfaz, y queda registrado.
2. **Mecanismos oficiales únicamente.** Nada de extraer cookies, tokens de sesión web ni credenciales de otras aplicaciones. Cuando un proveedor ofrece una CLI oficial (Claude Code, Codex CLI, OpenCode), JAYU la invoca como proceso externo con la sesión que el usuario ya inició en esa herramienta.
3. **Personalidad, memoria y herramientas independientes del modelo.** El "cerebro" es intercambiable; ORION (prompt de personalidad, memoria, voz, permisos) vive fuera del proveedor.
4. **Claves cifradas.** Las claves API se guardan con DPAPI (Credential Manager), nunca en JSON plano ni en el repositorio.
5. **Sin pérdida de funcionalidad al cambiar de proveedor.** Si un proveedor no soporta visión o herramientas, el hub degrada la capacidad, no la sesión.

## 2. Capas

```
Panel (apps/settings)  ─┐
                        ├─ ProviderRouter  (selección manual/automática, respaldo por cuota)
ORION core (memoria,    │      │
personalidad, permisos)─┘      ├─ ProviderAdapter (trait)  ← implementado por cada proveedor
                               │     ├─ OpenAiCompatible  (NVIDIA NIM, Ollama, otros)
                               │     ├─ GeminiApi         (nivel gratuito)
                               │     ├─ CliProvider      (Claude Code, Codex CLI, OpenCode)
                               │     └─ ...               (manifiesto, sin recompilar)
                               └─ UsageLedger  (consumo, límites, disponibilidad por proveedor)
```

## 3. Interfaz de proveedor

Cada adaptador declara, sin ejecutar nada:

- `id`, `display_name`, `kind` (`openai_compatible` | `gemini` | `cli` | `local`)
- `capabilities`: `text`, `vision`, `tools`, `streaming`, `max_context`
- `auth`: `none` | `api_key` (DPAPI) | `cli_session` (sesión gestionada por la CLI oficial)
- `cost_class`: `free_tier` | `subscription` | `local` | `paid` (los `paid` están bloqueados por defecto)
- `quota`: fuente de límites (cabeceras de respuesta, panel del proveedor o contador local)
- `models`: lista obtenida dinámicamente del endpoint `/models` cuando el proveedor lo ofrece; si no, lista local

Operaciones: `list_models()`, `complete(request) -> stream`, `health()`, `quota_status()`.

## 4. Proveedores previstos

| Proveedor | Mecanismo oficial | Coste | Notas |
|---|---|---|---|
| Gemini | API de Google AI Studio (clave) | Nivel gratuito con cuotas | Verificar límites vigentes antes de activar |
| NVIDIA NIM — Nemotron 3.5 Super VL, Lightning, Bolt | API compatible con OpenAI (clave de cuenta de desarrollador) | Según condiciones de NVIDIA | **Pendiente de verificar** qué parte es gratuita; bloqueado como `paid` hasta confirmarlo |
| Ollama (modelos locales) | HTTP local `localhost:11434` | 0 € | Sin salida a internet |
| Claude Code | CLI oficial con la sesión del usuario | Suscripción existente | Se invoca como proceso; sin extraer tokens |
| Codex CLI / OpenCode | CLI oficial | Según su plan | Igual que Claude Code |
| ChatGPT | Sin API incluida en la suscripción | — | Solo si OpenAI ofrece un mecanismo oficial sin coste adicional; pendiente |

Los modelos Nemotron se tratan como cualquier modelo de un proveedor `openai_compatible`: el nombre del modelo y sus capacidades (visión, herramientas) vienen del manifiesto o de `/models`, no están escritos en el código.

## 5. Selección y respaldo

- **Manual:** el usuario fija un proveedor en el panel.
- **Automática:** el router elige por capacidad requerida, coste (`free_tier` y `local` primero) y disponibilidad.
- **Respaldo ante cuota agotada:** si `quota_status()` indica agotamiento o la respuesta es 429, el router pasa al siguiente proveedor compatible y lo anota en el registro. No reintenta en bucle.
- **Coste cero:** un proveedor `paid` nunca se selecciona automáticamente.

## 6. Memoria y contexto compartidos

- La memoria de ORION es local y cifrada; cada proveedor recibe solo el contexto que el usuario autoriza para esa sesión (por proveedor, con indicación visible).
- Ningún proveedor recibe credenciales, rutas privadas o datos de otros proveedores sin permiso.

## 7. Estadísticas y límites

El panel muestra por proveedor: peticiones, tokens (si el proveedor los informa), cuota restante conocida y estado. Claude Code conserva su módulo de estadísticas existente como fuente de datos autorizada. Otros proveedores tienen adaptador de estadísticas que lee solo lo que la API o la CLI exponen.

## 8. Añadir un proveedor sin recompilar

Un proveedor `openai_compatible` o `local` se define con un manifiesto JSON en `%APPDATA%\JAYU-OS\providers\`:

```json
{
  "id": "example",
  "display_name": "Ejemplo",
  "kind": "openai_compatible",
  "base_url": "https://api.example.com/v1",
  "auth": "api_key",
  "cost_class": "free_tier",
  "capabilities": ["text", "tools"]
}
```

La clave se introduce en el panel y se cifra. Los manifiestos no ejecutan código.

## 9. Lo que no está hecho

- Ningún adaptador está implementado ni probado contra un servicio real.
- No se ha verificado el coste ni los límites de ningún proveedor en este entorno.
- El panel de consumo y el router son diseño.
