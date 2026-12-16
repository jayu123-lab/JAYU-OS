# ORION AI HUB — arquitectura y estado

Estado: **implementado en la rama `feature/orion-ai-hub`, con pruebas parciales** (ver sección 4). Es una app independiente (`jayu-orion.exe`) en `apps/orion`. Guía de uso, datos y recuperación: [apps/orion/README.md](../apps/orion/README.md).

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
   ├─ límites        → 20 pet/min, 2 plazas, Consejo máx. 3 (con sintetizador) y 1 ronda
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

## 4. Estado actual (tras las correcciones, commit 1955e9b)

**Verificado en vivo**

- Codex: estado, cuenta (Plus), modelos y cuota oficial (ventanas 5 h / 7 d y créditos).
- OpenCode: servidor local seguro; 14 modelos gratuitos, 169 de pago bloqueados, 0 desconocidos.
- Rendimiento (release, Windows, 60 s en reposo, sin cuentas): CPU 359–578 ms en 60 s (0,6–1 % de un núcleo, tres mediciones; antes ~75 % por la animación en reposo); `jayu-orion` + 6 `msedgewebview2`; ~356 MB en total (exe ~31 MB working set / ~6 MB privada, el resto WebView2); cierre en 55 ms sin procesos vivos.

**Envío por proveedor**

- **OpenCode:** único con envío habilitado. Solo modelos con todos los precios a 0, herramientas denegadas, cancelación con abort y borrado de sesión (o se mata el servidor). Envío real aún no probado con un mensaje.
- **Codex: bloqueado.** ORION arranca `codex app-server` con herramientas desactivadas (`--disable` de shell_tool, apps, plugins, navegador, computer use, etc.), web search desactivada y los MCP del usuario con `enabled=false`, y verifica con `experimentalFeature/list` y `mcpServerStatus/list` antes de cada turno. En codex-cli 0.177.3 `unified_exec` sigue activa y no se puede desactivar por ninguna vía oficial probada. Se desbloqueará cuando Codex lo permita o por decisión explícita del propietario (constante `UNIFIED_EXEC_OK_WHEN_SHELL_TOOL_OFF`; no recomendado). Protección de créditos: con créditos comprados y una ventana al 95 % o más, o límite alcanzado, se detiene.
- **GPT:** implementado, no probado con cuenta real. Modelos bloqueados salvo la declaración «Confirmo que mi cuenta no tiene créditos comprados» (Configuración → Cuentas). `aud` estricto y generación de sesión contra carreras al desconectar. Sin verificación JWKS.
- **Gemini:** envío bloqueado en esta fase (`agy` no instalado, no verificado). La declaración de plan gratuito existe pero no desbloquea el envío.

**Arranque y procesos**

- El arranque no lanza ningún proceso de proveedor; el estado se consulta con «Comprobar». Nunca cambia de proveedor ni de modelo por sí solo.
- ORION se mete en un Job Object kill-on-close al arrancar: hijos y nietos mueren con él. Kill de árbol por PID.

**Memoria**

- Migración que cifra datos antiguos. Base cifrada sin clave: error. La clave nunca se regenera si DPAPI falla (`startup-error.txt` explica `MissingMemoryKey` o base corrupta).
- Presupuesto de tokens con reserva previa y conciliación posterior.

**Consejo y límites**

- Máx. 3 proveedores contando el sintetizador; se detiene si un miembro agota su cuota. Chat, revisión y Consejo comparten 2 plazas.

**Limitaciones y pendiente**

- Diálogos de Consejo/revisión y declaraciones no probados con la ventana real (solo lógica y humo).
- Al reconstruir el orquestador (cambiar declaración o personalidad) se reinicia el contador de ritmo.
- Una base de memoria escrita por la versión intermedia 1955e9b (nunca usada fuera de pruebas temporales) podría conservar un prefijo `raw1:` de más al migrar; no aplica a perfiles nuevos.
- Si un modelo de OpenCode no declara `limit.output`, ORION reserva 32 768 tokens pero OpenCode no impone ese tope: el cargo real puede superar la reserva (el presupuesto queda saturado, nunca ignorado).
- GPT puede enviar si el propietario activa la declaración de no tener créditos y autoriza un modelo: es una decisión explícita del propietario.
- Un proveedor bloqueado por no confirmar su parada y las plazas que retiene sobreviven a cambiar la personalidad o una declaración; solo se liberan reiniciando ORION.
- Incidente: durante el desarrollo se ejecutó una vez un cierre por nombre de proceso (`opencode.exe`); no se repetirá, la app solo cierra procesos por PID propios.
- Medición con 3 monitores y en uso real.
- Fuera de fase: NVIDIA NIM, Ollama, Claude Code, clave de Gemini API, router automático, respaldo por cuota y manifiestos.
- Icono propio, instalador, autoarranque y bandeja.
- Varias peticiones a la vez (hoy 2 plazas).
- Recarga de la síntesis del Consejo como síntesis.
