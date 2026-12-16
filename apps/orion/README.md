# ORION AI HUB (jayu-orion.exe)

Aplicación de escritorio independiente que reúne cuentas de IA que el usuario ya tiene, con una memoria local compartida. Arquitectura: [docs/ORION-AI-HUB.md](../../docs/ORION-AI-HUB.md).

## 1. Qué es

- Es una app propia: `jayu-orion.exe` (Tauri + WebView2).
- JAYU OS sigue funcionando igual aunque ORION desaparezca.
- Vive en un workspace Cargo separado (`apps/orion/Cargo.toml`). No es miembro del workspace de JAYU OS ni de su CI.
- En esta fase no hay autoarranque, ni icono en la bandeja, ni instalador.

## 2. Ejecución local

Requisitos:

- Rust 1.97.0 instalado en `%USERPROFILE%\.cargo` (no está en el PATH).
- Build Tools de Visual Studio (MSVC).
- WebView2 Runtime.

```powershell
$env:PATH="$env:USERPROFILE\.cargo\bin;$env:PATH"
cd apps/orion
cargo build --release -p jayu-orion
```

El ejecutable queda en `apps/orion/target/release/jayu-orion.exe`.

Pruebas:

```powershell
cd apps/orion
cargo test --workspace --features orion-hub-core/mocks
cargo clippy --workspace --all-targets --features orion-hub-core/mocks -- -D warnings

# desde la raíz del repositorio
cargo test -p norbanner-orion

# interfaz
cd apps/orion/ui
node --test tests/sphere.test.mjs tests/render.test.mjs tests/classify.test.mjs
```

## 3. Datos

Todo vive en `%LOCALAPPDATA%\JAYU-ORION\`. Se puede cambiar con la variable `JAYU_ORION_DATA_DIR` (pensada para pruebas).

| Ruta | Contenido |
|---|---|
| `memory\orion.sqlite3` | Memoria. Campos sensibles cifrados con ChaCha20-Poly1305. La clave (32 bytes aleatorios) se guarda protegida con DPAPI. |
| `secrets\` | Credenciales propias de ORION, protegidas con DPAPI, un espacio por proveedor. |
| `sandbox\` | Carpeta vacía. Es el directorio de trabajo de los procesos hijos. |
| `orion-personality.md` | Personalidad de ORION. Editable. |
| `settings.json` | Solo datos no secretos (modelos autorizados, `gemini_plan_declared_free`). |
| `startup-error.txt` | Solo aparece si ORION falla al arrancar. |

Al abrir una base antigua con datos sin cifrar, una migración los cifra (todo o nada). Si la base está cifrada y falta la clave, ORION da error y no abre. La clave nunca se regenera si DPAPI falla: `startup-error.txt` explica el motivo (`MissingMemoryKey` o base corrupta). El presupuesto de tokens se reserva antes de enviar y se concilia al terminar.

Cifrado de campos: contenido de mensajes, resúmenes, decisiones, títulos de tareas, registro de errores y acciones, notas de revisiones y de archivos.

Quedan en claro, a propósito, para poder listar y buscar: títulos de proyectos y conversaciones, temas de decisiones, nombres de proveedor y modelo, roles, orígenes, rutas, estados y fechas. No pongas secretos ahí.

ORION no toca `%APPDATA%\JAYU OS` ni `shell.json`.

## 4. Estado de los proveedores

| Proveedor | Estado actual |
|---|---|
| **Codex** | **Envío bloqueado.** Verificado en vivo: estado, cuenta (ChatGPT Plus conectada), modelos y cuota oficial (ventanas de 5 h y 7 d, y créditos). ORION arranca `codex app-server` con las herramientas desactivadas (`--disable` de `shell_tool`, apps, plugins, navegador, computer use, etc.), la búsqueda web desactivada (`web_search=disabled`) y los servidores MCP del usuario forzados a `enabled=false`. Antes de cada turno lo comprueba con `experimentalFeature/list` y `mcpServerStatus/list`. En codex-cli 0.177.3 la función `unified_exec` sigue activa y no se ha podido desactivar por ninguna vía oficial probada, así que el envío se bloquea para garantizar que Codex no ejecuta comandos. Se desbloqueará cuando una versión de Codex permita desactivarla, o por decisión explícita del propietario cambiando la constante `UNIFIED_EXEC_OK_WHEN_SHELL_TOOL_OFF` (**no se recomienda**). Protección de créditos: si hay créditos comprados y una ventana está al 95 % o más, o se alcanzó el límite, ORION se detiene. |
| **OpenCode 1.18.31** | **Único proveedor con envío habilitado en esta fase.** Solo se usan modelos con TODOS los importes de precio a 0 **y con límite de salida (`limit.output`) declarado**; los que no lo declaran quedan bloqueados. Sin sustitución automática del servidor: si deja de responder bien, ORION lo detiene y pide reintentar. Verificado en vivo: 14 gratuitos, 169 de pago bloqueados, 0 desconocidos. Servidor local con contraseña aleatoria, solo 127.0.0.1. Herramientas denegadas. Al cancelar, ORION aborta la petición y borra la sesión, o mata el servidor. Excluidos: proveedores anthropic, ollama, github-copilot, copilot y nvidia, y los modelos Claude. Los modelos de OpenAI dentro de OpenCode quedan bloqueados. **El envío real todavía no se ha probado con un mensaje** (pendiente de la prueba del propietario). |
| **GPT (Sign in with ChatGPT)** | Implementado según el devkit oficial de OpenAI (PKCE S256, callback en loopback, Responses API con `store:false`). **No probado con cuenta real.** Sus modelos quedan bloqueados salvo que actives en Configuración → Cuentas «Confirmo que mi cuenta no tiene créditos comprados» (OpenAI indica que el uso cuenta contra el plan o los créditos disponibles). Se valida `aud` de forma estricta, y una generación de sesión evita carreras al desconectar. No se verifica la firma JWKS del id_token. Los nombres de modelo por defecto no están confirmados. |
| **Gemini (Antigravity `agy`)** | **Envío bloqueado en esta fase.** `agy` no está instalado en este equipo y no se ha verificado. La declaración «Declaro que uso el plan gratuito» (`gemini_plan_declared_free`) está disponible, pero no desbloquea el envío. La clave de Gemini API está bloqueada. |

### Arranque

- ORION no lanza ningún proceso de proveedor al arrancar. El estado se consulta con «Comprobar» (por proveedor o «Comprobar todo»).
- ORION nunca cambia de proveedor ni de modelo por su cuenta.

### Procesos

- Al arrancar, ORION se mete en un Job Object con kill-on-close. Todos los hijos y nietos mueren con él.
- Para detener un proceso concreto se mata su árbol por PID (`taskkill /PID <pid> /T /F`). La app solo cierra procesos con PID propios.

## 5. Cómo conectar cada cuenta

ORION nunca pide contraseñas. El inicio de sesión lo hace siempre la herramienta oficial. Abre Configuración → Cuentas y pulsa «Comprobar» para ver el estado.

- **Codex:** botón Conectar. Abre el login oficial de ChatGPT. También sirve `codex login` en una terminal.
- **OpenCode:** ejecuta `opencode auth login` en una terminal.
- **GPT:** botón Conectar. Abre auth.openai.com en el navegador.
- **Gemini:** instala `agy` desde https://antigravity.google/docs/install/ y pulsa Conectar (lanza `agy login`).

Después, autoriza los modelos que quieras usar en Configuración → Modelos. Sin autorización no se envía nada.

### Cómo activar las declaraciones

Las declaraciones están en Configuración → Cuentas, en la tarjeta de cada proveedor.

1. Marca el interruptor. No queda activado hasta que confirmes en el diálogo («Sí, lo confirmo»).
2. **GPT:** «Confirmo que mi cuenta no tiene créditos comprados: ORION puede usar el plan» (`gpt_plan_only_confirmed`). Sin ella, los modelos de GPT siguen bloqueados. Si no es cierto, podrías gastar créditos.
3. **Gemini:** «Declaro que uso el plan gratuito» (`gemini_plan_declared_free`). No se puede verificar y no desbloquea el envío mientras la prueba con `agy` real siga pendiente.
4. Para quitarla, desmarca el interruptor. Se guarda en `settings.json`.
5. Cambiar una declaración reconstruye el orquestador y reinicia el contador de ritmo (peticiones por minuto).

## 6. Modos

- **Individual:** un proveedor, un modelo.
- **Revisión cruzada:** solo si la pides de forma explícita.
- **Consejo ORION:** pide confirmación explícita. Máximo 3 proveedores **contando el sintetizador**, 1 ronda. Se detiene si un miembro agota su cuota. Chat, revisión y Consejo comparten 2 plazas simultáneas. La síntesis va etiquetada. Aviso fijo: «el consenso no garantiza la verdad».

La coordinación automática y el cambio automático de proveedor están desactivados. No existen en el código.

## 7. Consumo de recursos

Medido en release, en Windows, durante 60 s en reposo tras abrir la app, sin cuentas conectadas:

- CPU de `jayu-orion.exe` y sus hijos: entre 359 y 578 ms en 60 s (tres mediciones), es decir, 0,6–1 % de un núcleo. Antes de quitar la animación en reposo era ~75 %.
- Procesos: `jayu-orion` y 6 `msedgewebview2`.
- Memoria total: ~356 MB. El exe usa ~31 MB de working set (~6 MB de memoria privada); el resto es WebView2.
- Cierre: 55 ms, sin procesos vivos.

Pendiente: medición con 3 monitores y en uso real.

## 8. Limitaciones reales

- Codex: envío bloqueado (`unified_exec` no se puede desactivar en codex-cli 0.177.3).
- OpenCode: el envío real aún no se ha probado con un mensaje.
- GPT: no probado con cuenta real; sin verificación de firma JWKS; modelos por defecto sin confirmar.
- Gemini: `agy` no está instalada; envío bloqueado; coste no verificable.
- Los diálogos de Consejo y revisión y las declaraciones no se han probado con la ventana real (solo lógica y pruebas de humo).
- Al reconstruir el orquestador (cambiar declaración o personalidad) se reinicia el contador de ritmo.
- La síntesis del Consejo, al recargar, se muestra como respuesta normal.
- Solo se atienden 2 peticiones a la vez.
- El icono es provisional (el de JAYU OS).
- Sin autoarranque, bandeja ni instalador.
- Consumo: falta la medición con 3 monitores y en uso real.
- Una base de memoria escrita por la versión intermedia 1955e9b (nunca usada fuera de pruebas temporales) podría conservar un prefijo `raw1:` de más al migrar; no aplica a perfiles nuevos.
- OpenCode no permite fijar un máximo de salida por mensaje: ORION reserva el `limit.output` declarado y bloquea los modelos que no lo declaran.
- Auditoría final de Codex (9e3b69f, única por decisión del propietario): sin hallazgos críticos. Lo que quedó abierto se resolvió **bloqueando**: sin sustitución automática del servidor de OpenCode y sin modelos sin límite de salida declarado. Codex sigue bloqueado (además, su turno podría no confirmar la interrupción tras un error). Si se pierde la respuesta al crear una sesión de OpenCode, puede quedar una sesión vacía en el OpenCode local (sin mensaje enviado). Estos bloqueos no se han re-auditado. Detalle en `docs/ORION-AI-HUB-CONTINUIDAD.md`.
- GPT puede enviar si el propietario activa la declaración de no tener créditos y autoriza un modelo: es una decisión explícita del propietario.
- Un proveedor bloqueado por no confirmar su parada y las plazas que retiene sobreviven a cambiar la personalidad o una declaración; solo se liberan reiniciando ORION.
- Incidente: durante el desarrollo se ejecutó una vez un cierre por nombre de proceso (`opencode.exe`). No se repetirá; la app solo cierra procesos por PID propios.

## 9. Recuperación

- Cerrar ORION: cierra la ventana (o `Stop-Process` por su PID). Los procesos hijos mueren con él (Job Object).
- Si no arranca: lee `%LOCALAPPDATA%\JAYU-ORION\startup-error.txt`. Si indica `MissingMemoryKey`, falta la clave de la memoria: no borres la base; restaura la clave (la protegida con DPAPI de este usuario) o, si aceptas perder la memoria, elimina `memory\`.
- Borrar ORION: elimina `apps/orion/target` y `%LOCALAPPDATA%\JAYU-ORION`. Pierdes la memoria y las credenciales de ORION. Las credenciales propias de Codex, OpenCode y `agy` no se tocan.
- Revocar el acceso de GPT: desde los ajustes de ChatGPT.
- JAYU OS no se ve afectado.
- Volver a la rama estable `feature/orion-desktop-v0.2`: `git worktree remove ../JAYU-OS-ai-hub`.

## 10. Seguridad

- Sin cookies del navegador.
- Sin tokens de otras aplicaciones.
- Sin endpoints privados: solo CLIs y APIs oficiales.
- Secretos y clave de memoria con DPAPI.
- Redacción de secretos en los registros.
- Sin puertos abiertos al exterior (OpenCode y callback de GPT solo en 127.0.0.1).
- La interfaz no usa `innerHTML`. CSP estricta (`script-src 'self'`).
- El contenido de los modelos se trata como datos, nunca como instrucciones.
- Sin consentimiento por conversación y proveedor, solo sale el mensaje actual.
