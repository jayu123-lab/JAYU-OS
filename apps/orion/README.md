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

Cifrado de campos: contenido de mensajes, resúmenes, decisiones, títulos de tareas, registro de errores y acciones, notas de revisiones y de archivos.

Quedan en claro, a propósito, para poder listar y buscar: títulos de proyectos y conversaciones, temas de decisiones, nombres de proveedor y modelo, roles, orígenes, rutas, estados y fechas. No pongas secretos ahí.

ORION no toca `%APPDATA%\JAYU OS` ni `shell.json`.

## 4. Estado de los proveedores

| Proveedor | Estado verificado |
|---|---|
| **Codex** | Verificado en vivo sin consumir cuota: `initialize`, `account/read` (conectado con ChatGPT Plus), `model/list` (9 modelos incluidos en el plan) y `account/rateLimits/read` (cuota oficial). El envío de turnos (`thread/start`, `turn/start`, interrupción) está implementado según el esquema oficial generado por codex-cli 0.177.3 y **no está probado con mensajes reales**. Se usa sandbox de solo lectura, approvals `never`, aprobaciones denegadas y cwd vacío. Limitación: ORION aborta el turno al detectar uso de herramienta, pero un comando de solo lectura podría haber empezado. |
| **OpenCode 1.18.31** | Servidor local verificado en vivo: contraseña aleatoria, 401 sin ella, solo 127.0.0.1. Clasificó 183 modelos y 14 son gratuitos. Una sesión con regla deny-all fue aceptada. El envío de mensajes sigue el OpenAPI instalado y **no está probado con mensajes reales**. Excluidos: proveedores anthropic, ollama, github-copilot, copilot y nvidia, y los modelos Claude. Los modelos de OpenAI dentro de OpenCode quedan bloqueados (en este equipo usan clave API de pago). |
| **GPT (Sign in with ChatGPT)** | Implementado según el devkit oficial de OpenAI: discovery en auth.openai.com, PKCE S256, callback en loopback `127.0.0.1/auth/callback`, scopes con `chatgpt.tokens.use.direct`, Responses API con `store:false`. **No probado con cuenta real.** Según la documentación, vale para proyectos personales locales/open source y cuentas Plus/Pro. Se comprueba al conectar: si el token no trae `chatgpt.tokens.use.direct`, queda bloqueado. No se verifica la firma JWKS del id_token (sí `iss`, `aud`, `nonce`, `exp` y `sub`). Los nombres de modelo por defecto no están confirmados. |
| **Gemini (Antigravity `agy`)** | Implementado, **no probado**: la CLI no está instalada en este equipo (ORION no la instala). Estado "no instalado". El coste no se puede verificar por API, así que queda bloqueado salvo que el usuario declare plan gratuito (`gemini_plan_declared_free` en `settings.json`; consta como "declarado, no verificado"). La clave de Gemini API está bloqueada en esta fase. |

## 5. Cómo conectar cada cuenta

ORION nunca pide contraseñas. El inicio de sesión lo hace siempre la herramienta oficial.

- **Codex:** botón Conectar. Abre el login oficial de ChatGPT. También sirve `codex login` en una terminal.
- **OpenCode:** ejecuta `opencode auth login` en una terminal.
- **GPT:** botón Conectar. Abre auth.openai.com en el navegador.
- **Gemini:** instala `agy` desde https://antigravity.google/docs/install/ y pulsa Conectar (lanza `agy login`).

Después, autoriza los modelos que quieras usar en Configuración → Modelos. Sin autorización no se envía nada.

## 6. Modos

- **Individual:** un proveedor, un modelo.
- **Revisión cruzada:** solo si la pides de forma explícita.
- **Consejo ORION:** pide confirmación explícita. Máximo 3 proveedores, 1 ronda, concurrencia 2. La síntesis va etiquetada. Aviso fijo: "el consenso no garantiza la verdad".

La coordinación automática y el cambio automático de proveedor están desactivados. No existen en el código.

## 7. Consumo de recursos

Medición inicial en prueba de humo (release):

- `jayu-orion.exe`: 41,0 MB de working set, 8,1 MB de memoria privada.
- WebView2: 103,6 MB.
- CPU en reposo: ~1,6 % de un núcleo durante los primeros 5 s tras el arranque.
- Cierre: 67 ms, con los procesos hijos eliminados.

Pendiente: medición prolongada en reposo con 3 monitores.

## 8. Limitaciones reales

- Codex, OpenCode y GPT: el envío real de mensajes no está probado.
- GPT: no probado con cuenta real; sin verificación de firma JWKS; modelos por defecto sin confirmar.
- Gemini: `agy` no está instalada; sin probar. Coste no verificable.
- Codex: el turno se aborta al detectar herramienta, pero un comando de solo lectura podría haber empezado.
- OpenCode: los modelos de OpenAI quedan bloqueados en este equipo.
- La síntesis del Consejo, al recargar, se muestra como respuesta normal.
- Solo se atiende una petición a la vez.
- El icono es provisional (el de JAYU OS).
- Sin autoarranque, bandeja ni instalador.
- Consumo en reposo: solo medición inicial.

## 9. Recuperación

- Cerrar ORION: cierra la ventana o ejecuta `Stop-Process -Name jayu-orion`. Los procesos hijos mueren con él (Job Object).
- Si no arranca: lee `%LOCALAPPDATA%\JAYU-ORION\startup-error.txt`.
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
