# ORION AI HUB — documento de continuidad

Estado a 16/12/2026, noche (fin de la sesión de pruebas reales). Sirve para retomar el trabajo sin perder contexto.

> **No es una versión terminada.** Ver «Pruebas reales del 16/12» y «Pendiente al retomar».

## Ubicación

- Repositorio privado: `jayu123-lab/JAYU-OS`.
- Rama estable (NO tocar): `feature/orion-desktop-v0.2` @ `2f46103`, clon en `C:\Users\User\JAYU-OS`.
- Rama de trabajo: `feature/orion-ai-hub`, worktree en `C:\Users\User\JAYU-OS-ai-hub`.
- Commits de la rama (desde `2f46103`):
  `cb7bee1` app inicial → `1955e9b` correcciones revisión 1 → `fa92612` revisión 2 →
  `888f7cf` revisión 3 → `3ff2b99` carreras de parada → `51e3f1a` ciclo de vida desacoplado →
  `07abd7c`/`9e3b69f` auditoría → `bcc192f` bloqueos de la auditoría final → `525a135` arreglos de
  pruebas reales (GPT, OpenCode 1.x) → commit final de la sesión con el adaptador OpenCode 2.x.
- Ejecutable: `C:\Users\User\JAYU-OS-ai-hub\apps\orion\target\release\jayu-orion.exe`.
- Datos de ORION: `%LOCALAPPDATA%\JAYU-ORION` (variable `JAYU_ORION_DATA_DIR` para pruebas).

## Reglas del propietario (vigentes)

- JAYU OS no se instala ni se modifica. ORION se prueba como app independiente.
- No fusionar ramas. No publicar releases. No comprar créditos ni activar facturación.
- No añadir funcionalidades en esta fase; solo corregir seguridad, estabilidad, privacidad o costes.
- Nunca cerrar procesos por nombre de forma global; solo procesos lanzados por ORION (por PID).
- Push de `feature/orion-ai-hub` autorizado por el propietario el 16/12 tras la auditoría final.

## Cómo compilar y probar

Rust 1.97.0 está en `%USERPROFILE%\.cargo` sin PATH:

```powershell
$env:PATH="$env:USERPROFILE\.cargo\bin;$env:PATH"
cd C:\Users\User\JAYU-OS-ai-hub\apps\orion
cargo fmt --all --check
cargo clippy --workspace --all-targets --features orion-hub-core/mocks -- -D warnings
cargo test --workspace --features orion-hub-core/mocks
cargo build --release -p jayu-orion
cd ..\..; cargo test -p norbanner-orion --locked
cd apps\orion\ui; node --test tests/sphere.test.mjs tests/render.test.mjs tests/classify.test.mjs
```

NO ejecutar `cargo check/build` sobre el workspace raíz: regenera
`apps/settings/src-tauri/gen/schemas/*.json` de JAYU OS. Si ocurre:
`git restore -- apps/settings`. Comprobación de integridad:
`git diff --stat 2f46103 HEAD -- . ':!apps/orion' ':!docs'` solo debe mostrar
`crates/norbanner-orion/src/lib.rs`.

Último resultado (51e3f1a): 178 pruebas ORION ×3 pasadas sin fallos, 35 de memoria,
21 de UI, fmt y clippy limpios; humo release: ventana OK, sin procesos de proveedor,
CPU en reposo 0,3–1 % de un núcleo, ~355 MB (WebView2), cierre ~60 ms sin procesos vivos.

## Estado de proveedores

| Proveedor | Envío | Motivo |
|---|---|---|
| OpenCode | Habilitado con bloqueos | CLI 2.x preferida (1.x de respaldo). Solo modelos a precio 0 con límite de salida declarado y autorizados; `opencode-go` bloqueado; permisos `ask` con rechazo automático; sin MCP; sin sustitución automática de servidor. Ver «Pruebas reales del 16/12». |
| Codex | Bloqueado | `unified_exec` sigue activa en codex-cli 0.177.3 y no se puede desactivar por vías oficiales. |
| GPT | Bloqueado salvo declaración | Requiere declarar "sin créditos comprados". Apertura del navegador corregida (16/12), sin probar con cuenta real. |
| Gemini | Bloqueado | `agy` no instalado; no verificable. |

## Auditoría Codex

- Revisiones 1–4 hechas; hallazgos corregidos en los commits indicados.
- Revisión de `3ff2b99`: NO por (A) interbloqueo al cancelar en OpenCode, (B) sustitución
  cancelada que libera el mutex sin registrar la parada, (C) espera del hijo sin plazo,
  (D) prueba manual del navegador contra el job equivocado. Corregido en `51e3f1a`
  (`hub-core/src/lifecycle.rs`).
- Revisión de `51e3f1a`: A–D resueltos; 3 IMPORTANTES nuevos → corregidos en `07abd7c`.
- Verificación de `07abd7c`: 2 IMPORTANTES → corregidos en `9e3b69f` (rama subida a GitHub).
- **Auditoría final única de `9e3b69f`** (por orden del propietario, sin más rondas): sin
  hallazgos CRÍTICOS; dictamen NO para la prueba completa. Abiertos y tratados así:

| Hallazgo | Tratamiento |
|---|---|
| A. Un envío que inició la sustitución de un servidor no sano podía arrancar otro tras una parada explícita | **Bloqueada la sustitución automática** (`lifecycle.rs` `acquire`): el envío se detiene con "vuelve a intentarlo" y solo una llamada nueva arranca servidor |
| B. Modelos sin `limit.output` se normalizaban a 32 768 y podían pasar la reserva | **Bloqueados los modelos sin límite de salida declarado** (`opencode.rs`: clasificados `Unknown`) |
| Codex: turno que puede seguir tras un error sin interrupción confirmada; aviso tardío del lector | Sin cambio: **el envío de Codex ya está bloqueado** (`unified_exec`) |
| OpenCode: posible sesión vacía si se pierde la respuesta de `POST /session` | Documentado (MENOR): no se envía ningún mensaje; la sesión, si existe, queda vacía en el OpenCode local |

Estos bloqueos NO se han re-auditado con Codex (decisión del propietario de conservar cuota).

## Pruebas reales del 16/12 (propietario + Opus)

**OpenCode.** En modo Individual con Big Pickle, ORION devolvía «error de protocolo: el servidor de OpenCode no responde».
- Hay dos `opencode` en el PATH: `C:\ProgramData\chocolatey\bin\opencode.exe` (1.18.31) y `C:\Users\User\go\bin\opencode.exe` (0.0.55, otro proyecto, incompatible). La app de escritorio oficial (OpenCode Desktop 2.5.1) trae su propia CLI: `C:\Users\User\AppData\Roaming\ai.opencode.desktop\cli\2.5.1-x64\opencode-cli.exe`.
- Causa 1: la CLI 1.18.31 recibe por SSE `session.status retry free_tier_limit` ("Free usage exceeded, subscribe to Go") y reintenta sin fin; ORION cortaba a los 30 s con un mensaje genérico. Con la misma cuenta y modelo, la CLI 2.5.1 responde.
- Causa 2 (bisección con `opencode-cli run --standalone` + `OPENCODE_CONFIG_DIR`): el config aislado de ORION con `"permissions":[{"action":"*","effect":"deny","resource":"*"}]` provoca "Free usage limit reached". Con permisos `ask` (o config vacío) Big Pickle responde «hola». El agente propio y `plugins: []` no son la causa.
- La cuota gratuita NO estaba agotada.

**Solución aplicada.**
- `525a135`: detección del estado retry/free_tier_limit (aborta, error claro, nunca sigue la suscripción), plazo de 300 s para el mensaje, selección del primer `opencode` 1.x del PATH por `--version`, ruta y versión visibles en Cuentas.
- Adaptador 2.x (`providers/opencode_v2.rs`): elige la CLI 2.x más alta (PATH + `%APPDATA%\ai.opencode.desktop\cli\*`), si no hay usa 1.x. Servidor privado `serve --hostname 127.0.0.1 --port 0` con basic auth (`opencode` + `OPENCODE_SERVER_PASSWORD`), config aislado en `<workdir>\opencode-config` (no carga MCP ni config del propietario; verificado con `/api/config` y `/api/mcp`), permisos `ask` con rechazo automático de todo permiso/formulario/herramienta (→ Blocked), coste revalidado antes de cada prompt, `opencode-go` bloqueado (suscripción).
- No se usa el servicio en segundo plano del propietario (`127.0.0.1:28894`).

**GPT.** «Conectar» abría la carpeta Documentos: `explorer.exe` no acepta la URL OAuth larga. Ahora ORION abre `http://127.0.0.1:{port}/auth/start?k=<clave de un uso>`, que redirige (302) a la URL oficial de auth.openai.com. Validaciones del callback intactas. **No probado aún con la cuenta real.**

**Pruebas reales enviadas hoy (todas a Big Pickle, gratis verificado):** 4 con la CLI 1.18.31 (sin respuesta), 2 de diagnóstico con 2.5.1 oficial («hola»), 6 de bisección de config, y las del adaptador 2.x indicadas en el commit final.

## Pendiente al retomar

1. Prueba real del adaptador 2.x (16/12, una sola): catálogo OK (big-pickle Free, output 32000, autorizado); YA NO hay «Free usage limit reached»; el modelo empezó a responder (`session.text.started`), pero el test cortó a los 3 s porque bajo `cfg(test)` `MESSAGE_TIMEOUT` (opencode.rs ~línea 84) vale 3 s (en la app real son 300 s). Para repetirla, dar al test `live_opencode_v2_hola` un plazo propio de ≥60 s y ejecutar: `cd apps\orion; cargo test -p orion-hub-core --features mocks --lib live_opencode_v2_hola -- --ignored --nocapture`.
   Permisos verificados en vivo sin modelo: con el config nuevo todas las acciones evalúan a `ask` (ninguna `allow`); `tool.use deny` se quitó porque fuerza deny y reactiva el rechazo del plan gratuito.
   Último estado: 241 pruebas OK (1 pasada final), 21 UI, fmt/clippy limpios, release compilado. Sin revisión Codex de los cambios del 16/12 (pendiente).
2. Probar ORION en la ventana real: OpenCode → Comprobar (debe mostrar la CLI 2.5.1) → autorizar Big Pickle → modo Individual «Di solo: hola».
3. Probar GPT → Conectar (debe abrir el navegador en auth.openai.com, no Documentos).
4. Verificar en vivo, con un prompt que intente usar una herramienta, que ORION la rechaza y devuelve Blocked (con permisos `ask`).
5. Test intermitente conocido: `a_fresh_server_with_a_strict_health_is_handed_out` (bajo carga, `.cmd` falso).
6. Siguiente fase (con autorización): re-auditar los bloqueos y el adaptador 2.x, revisar Codex/GPT/Gemini.

## Incidentes registrados

- Un escritor ejecutó una vez `taskkill /IM opencode.exe /F` (cierre global por nombre). No se repitió.
- Una comprobación regeneró 3 esquemas de `apps/settings`; restaurados, nunca llegaron a un commit.
- Una prueba manual abrió una pestaña local (`127.0.0.1`) en el Chrome del propietario.
- 16/12: las pruebas de diagnóstico crearon sesiones archivadas «ORION-diag» en el historial local de OpenCode del propietario (carpeta oc-sandbox del scratchpad).
