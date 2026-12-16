# ORION AI HUB — arquitectura y estado

Estado: **implementado en la rama `feature/orion-ai-hub`, con pruebas parciales**. Es una app independiente (`jayu-orion.exe`) en `apps/orion`. Guía de uso, datos y recuperación: [apps/orion/README.md](../apps/orion/README.md).

Este documento **sustituye** a las propuestas anteriores (NVIDIA NIM, Ollama, Claude Code como proveedor, router automático con respaldo por cuota y manifiestos de proveedor). Todo eso queda **fuera de esta fase**.

## 1. Principios

1. **Coste adicional cero.** Solo se usan cuentas y planes que el usuario ya tiene. Lo de pago o de coste desconocido se bloquea. No hay cambio automático de modelo ni de proveedor.
2. **Mecanismos oficiales únicamente.** Sin cookies, sin tokens de otras apps, sin endpoints privados. Se usan CLIs oficiales (Codex, OpenCode, `agy`) o el flujo oficial de OpenAI (GPT).
3. **Personalidad y memoria independientes del modelo.** Viven en ORION, no en el proveedor.
4. **Secretos con DPAPI.** Nunca en JSON plano ni en el repositorio.
5. **Local primero.** Nada sale del equipo sin autorización del usuario para ese modelo y consentimiento para esa conversación y proveedor.

## 2. Arquitectura

```
UI (WebView2, sin innerHTML)
   │  comandos Tauri (src-tauri)
   ▼
Orchestrator (hub-core)
   ├─ CostGuard      → solo modelos gratis/del plan y autorizados
   ├─ consent        → contexto solo con consentimiento
   ├─ límites        → 20 pet/min, concurrencia 2, Consejo máx. 3 y 1 ronda
   └─ redact         → secretos fuera de los registros
   │
   ├─ Codex     → codex app-server (CLI oficial)
   ├─ OpenCode  → servidor local 127.0.0.1 con contraseña
   ├─ GPT       → Sign in with ChatGPT (PKCE) + Responses API
   └─ Gemini    → Antigravity `agy` (CLI)
        │
        └─ procesos hijos dentro de un Job Object (mueren al cerrar ORION)

Memory (crates/norbanner-orion): SQLite local, campos sensibles cifrados
(ChaCha20-Poly1305, clave protegida con DPAPI).
```

Piezas:

- `apps/orion/hub-core`: contrato de proveedor, coste, consentimiento, orquestador, secretos, cifrado, procesos y los cuatro adaptadores.
- `apps/orion/src-tauri`: comandos, eventos y ajustes de la app.
- `apps/orion/ui`: interfaz (esfera, render, clasificación).
- `crates/norbanner-orion`: memoria compartida.

## 3. Reglas de ejecución

- Un modelo se usa solo si es gratuito o está incluido en el plan **y** el usuario lo autorizó.
- Sin consentimiento por conversación y proveedor, solo sale el mensaje actual.
- Sin respaldo automático: una llamada bloqueada simplemente se detiene.
- Modos: Individual; Revisión cruzada (solo explícita); Consejo ORION (confirmación explícita, máx. 3, 1 ronda, síntesis etiquetada, "el consenso no garantiza la verdad").
- El contenido de los modelos se trata como datos, no como instrucciones.

## 4. Implementado vs pendiente

**Implementado y verificado**

- Codex: conexión, cuenta, lista de modelos y cuota oficial, en vivo y sin consumir cuota.
- OpenCode: servidor local seguro, clasificación de 183 modelos (14 gratuitos), sesión con deny-all.
- Memoria cifrada por campo, secretos con DPAPI, Job Object, límites, CostGuard y consentimiento (pruebas con mocks).
- Interfaz y pruebas de UI.
- Prueba de humo de consumo (release): 41,0 MB, WebView2 103,6 MB, cierre en 67 ms.

**Implementado, sin probar con mensajes reales**

- Envío de turnos con Codex (según el esquema de codex-cli 0.177.3).
- Envío de mensajes con OpenCode (según el OpenAPI instalado).
- GPT completo (según el devkit oficial); sin cuenta real. No se verifica la firma JWKS del id_token.
- Gemini con `agy`: CLI no instalada en este equipo.

**Pendiente o fuera de fase**

- NVIDIA NIM, Ollama, Claude Code, clave de Gemini API.
- Router automático, respaldo por cuota y manifiestos de proveedor.
- Medición prolongada en reposo con 3 monitores.
- Icono propio, instalador, autoarranque y bandeja.
- Varias peticiones a la vez.
- Recarga de la síntesis del Consejo como síntesis (hoy se muestra como respuesta normal).
