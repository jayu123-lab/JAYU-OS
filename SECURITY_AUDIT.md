# SECURITY_AUDIT — JAYU OS — ORION Edition (base: Norbanner)

- **Proyecto base:** Norbanner (https://github.com/NobodyNot543/Norbanner)
- **Commit auditado (base):** `815425e3439e9f1d96dbe93b50ef176d9886d0d8` (rama `main`, "Release 0.1.87", 2026-12-15)
- **Versión del código:** 0.1.87 (workspace Cargo)
- **Licencia:** MIT. Se conservan `LICENSE` y la atribución original: "Copyright (c) 2026 Muelle contributors (original work this project is based on)".
- **Fecha de la auditoría:** 2026-12-15
- **Entorno de análisis:** contenedor Linux aislado. **No** se han descargado ni ejecutado instaladores o binarios publicados por el desarrollador. No se ha ejecutado ningún binario de Windows.

---

## 1. Resumen ejecutivo

- **No se han encontrado** puertas traseras, código ofuscado, keyloggers, extracción de credenciales/contraseñas, persistencia oculta ni conexiones de telemetría en el código fuente auditado.
- Se han encontrado **comportamientos que incumplen tus restricciones** y que se han corregido en el fork:
  1. El instalador **activaba el inicio automático** en cada instalación nueva.
  2. El instalador **lanzaba la shell** (que sustituye la barra de tareas) al terminar, con la casilla marcada por defecto.
  3. La **comprobación de actualizaciones** estaba activada por defecto (consulta a GitHub).
  4. La **geolocalización por IP** (ipapi.co / ipinfo.io) se usaba para el clima sin configurar ciudad, enviando la IP pública a terceros.
- Dependencias Rust: **5 avisos de vulnerabilidad (RustSec) en 3 crates, corregidos** por actualización de parche (`serde_json` ×3, `url`, `cookie`); el análisis final no muestra vulnerabilidades conocidas, pero quedan **6 avisos de mantenimiento sin corrección disponible**.
- Dependencias npm (frontend): **0 vulnerabilidades conocidas** según `pnpm audit`.
- **Limitación principal:** en este entorno **no es posible compilar ni probar la versión Windows** (el proxy bloquea `static.rust-lang.org`, necesario para el target `x86_64-pc-windows-*`). Los cambios de la Fase 2 quedan pendientes de un entorno Windows.

**Veredicto de Fase 1:** no hay riesgos graves de tipo malware en el código. Se puede avanzar a la Fase 2 **únicamente en VM o entorno aislado**, con los parches de este informe aplicados. No se instala nada en el Windows principal.

---

## 2. Alcance y método

| Área | Qué se revisó | Cómo |
|---|---|---|
| Código Rust (108 archivos, ≈53.800 líneas en `crates/` y `apps/`) | Red, registro, procesos, hooks, IPC, escritura en disco, criptografía/credenciales, `unsafe` | Búsqueda dirigida por patrones (APIs Win32, WinHTTP, `Reg*`, `Command::new`, `SetWindowsHookEx`, `WM_COPYDATA`, `fs::write`, etc.) + lectura de los módulos de riesgo |
| Instalador NSIS (`installer.nsi`, `hooks.nsh`) | Autostart, lanzamiento tras instalar, descargas, claves de registro | Lectura completa de hooks y de llamadas `ExecWait`, `NSISdl`, `WriteReg*` |
| Scripts de build y CI | `build.rs`, scripts PowerShell y Python, `.github/workflows/*.yml` | Lectura, búsqueda de descargas, secretos, permisos y disparadores |
| Dependencias Rust | `Cargo.lock` (518 paquetes), fuentes no crates.io, dependencias git | `cargo audit` (base RustSec, 1.650 avisos) + `cargo tree` |
| Dependencias npm | `apps/settings/pnpm-lock.yaml` | `pnpm install --frozen-lockfile --ignore-scripts` + `pnpm audit` |
| Binarios y ofuscación | Archivos ejecutables/DLL ocultos, `eval`, `atob`, bloques base64 | `git ls-files`, `file`, búsqueda de patrones |
| Frontend (WebView2) | CSP, recursos remotos, `fetch` | `tauri.conf.json` y búsqueda en `apps/settings/` |

**No cubierto (honestidad sobre el alcance):** la auditoría es **estática y dirigida**, no una revisión línea por línea de todo el código. Los 616 bloques `unsafe` (aprox.) no se han revisado uno a uno; se han revisado los de mayor riesgo (audio COM, WiFi, IPC, `transmute` en `audio_devices.rs`). No hay análisis dinámico (Procmon, Wireshark, ETW) porque requiere Windows.

---

## 3. Hallazgos

Severidad: **Alta** (incumple una restricción o puede afectar al sistema), **Media** (privacidad o superficie externa), **Baja / Informativa** (sin riesgo demostrado).

| ID | Sev. | Hallazgo | Evidencia | Estado |
|---|---|---|---|---|
| F-01 | Alta | El instalador activa el **inicio automático** en cada instalación nueva (`--autostart on` si `$UpdateMode <> 1`). | `apps/settings/src-tauri/installer/hooks.nsh` (`NSIS_HOOK_POSTINSTALL`) | **Corregido** (P1) |
| F-02 | Alta | El instalador **lanza la shell** al terminar (`RunAsUser norbanner.exe`) y la casilla "Ejecutar" está marcada. La shell sustituye la barra de tareas nada más arrancar. | `hooks.nsh` (POSTINSTALL), `installer.nsi` (`MUI_FINISHPAGE_RUN`) | **Corregido** (P1) |
| F-03 | Media | La **comprobación de actualizaciones** está activada por defecto: consulta diaria a `github.com/.../latest.json`. | `crates/norbanner-config/src/lib.rs` (`check_updates = true`), `apps/shell/src/app.rs` (2849, 2904, 2928) | **Corregido** (P2): ahora `false`. La descarga automática (`auto_update`) ya estaba en `false`. |
| F-04 | Media | **Geolocalización por IP** (`ipapi.co`, `ipinfo.io`) cuando el clima no tiene ciudad configurada: envía la IP pública del equipo a terceros. | `apps/shell/src/weather.rs` (`auto_location`) | **Corregido** (P3): `AUTO_LOCATION = false`; hay que escribir la ciudad. El clima está desactivado por defecto en la barra. |
| F-05 | Media | **Letras en línea**: `lrclib.net`, `unison.betterlyrics.org`, `api.betterlyrics.org`. Envían título, artista, álbum y duración de la canción en reproducción. | `apps/shell/src/lyrics.rs` (líneas 35–41, 157–163) | **Mitigado (fase 3).** Único host: `lrclib.net`. Unison y Better Lyrics quedan eliminados. Sólo se consulta con `dashboard.lyrics_online_consent = true` (desactivado por defecto) y con la isla activa; envía título, artista, álbum y duración. Pendiente: el interruptor de consentimiento en Ajustes. |
| F-06 | Baja | El instalador descarga el **bootstrapper de WebView2** desde `go.microsoft.com/fwlink/...` con `NSISdl`, sin comprobación de hash. | `installer.nsi` (línea ~620) | **Pendiente.** Dominio oficial de Microsoft; riesgo bajo. Recomendado: empaquetar el bootstrapper y verificar su firma. |
| F-07 | Informativa | **Hook global de teclado** (`WH_KEYBOARD_LL`). Inspecciona cada pulsación, pero sólo actúa sobre volumen, Win+1…9, Bloq Mayús/Bloq Num y la tecla Win. **No registra ni envía pulsaciones**: el callback no escribe en disco, no abre sockets ni llama a logs (sólo loguea errores de parseo de atajos). | `apps/shell/src/hotkeys.rs` (`keyboard`, líneas 115–190) | Verificado por lectura. Confirmar en prueba dinámica. |
| F-08 | Informativa | **Lectura de datos locales** sin transmisión detectada: `UserAssist` (historial de apps), `%USERPROFILE%\.claude\projects` (sólo recuento de tokens), ventanas abiertas (`tracker.rs`), Wi-Fi (la contraseña se entrega a Windows mediante `PasswordCredential`, no se guarda en Norbanner), claves HKCU del sistema. | `userassist.rs`, `claude_usage.rs`, `tracker.rs`, `wifi.rs` | Sin red en esos módulos. |
| F-09 | Informativa | **Canal IPC** por `WM_COPYDATA`: cualquier proceso **del mismo usuario** puede enviar comandos (`drawers`, `quit`, `wallpaper set <ruta>`, `scheme`, `desktop edit`). No hay comandos de apagado ni de sesión por IPC. | `crates/norbanner-shell/src/shell_link.rs`, `apps/shell/src/app.rs` (203, 309–330, 3761–3830) | Riesgo bajo (no es escalada de privilegios). Limitación conocida. |
| F-10 | Informativa | Procesos: `taskkill /f /im explorer.exe` + relanzamiento de `explorer.exe` al salir (sólo si "devolver a Windows"); `shutdown.exe` para apagado iniciado por la interfaz; `ShellExecuteW` con `open`/`runas` (UAC del sistema). **No** se encontró inyección de procesos (`WriteProcessMemory`, `CreateRemoteThread`, `VirtualAllocEx`). | `apps/shell/src/app.rs` (5396–5405), `session.rs` (221) | Comportamiento esperado de un shell. |
| F-11 | Informativa | **Tareas programadas / Run**: el inicio automático usa Task Scheduler con respaldo en `HKCU\...\Run` y `StartupApproved`. Es lo que F-01 activaba. | `crates/norbanner-shell/src/autostart.rs` | Ya no se activa en la instalación. Se puede activar a mano desde Ajustes. |
| F-12 | Baja | **Código unsafe**: ≈616 apariciones de `unsafe` en código FFI (COM de audio, WiFi, WinRT, GDI/D3D). Hay `transmute` de una vtable COM (`audio_devices.rs:217`) y lecturas `from_raw_parts` sobre datos de otras APIs. | `grep -rn unsafe` | Revisión manual parcial. Pendiente revisión completa. |
| F-13 | Baja | `scripts/subset-icons.py` descarga una fuente desde GitHub (`google/material-design-icons`) **sin hash**. Es un script manual, no parte de la compilación automática. | `scripts/subset-icons.py` (líneas 14–32) | Pendiente: fijar commit + SHA-256. |
| F-14 | Baja | **CI/Release**: acciones de terceros referenciadas por etiqueta (`actions/checkout@v4`, `signpath/...@v3`, `Swatinem/rust-cache@v2`) y no por SHA; el flujo de release usa secretos de firma y `contents: write`. | `.github/workflows/release.yml`, `ci.yml` | No afecta a un build local. Recomiendo fijar por SHA en el fork y **no** usar sus secretos. |
| F-15 | Baja | **Dependencias Rust** (`cargo audit`): 5 avisos de vulnerabilidad (`serde_json` ×3, `url`, `cookie`) y 4 paquetes retirados (serde 1.0.229, serde_core, serde_derive, pin-project-lite). | `Cargo.lock` | **Corregido** (ver §5). |
| F-16 | Baja | **Dependencias Rust sin corrección**: `chrono` (RUSTSEC-2026-0543), `proc-macro-error` (RUSTSEC-2024-0370), `zbus_names` (RUSTSEC-2026-0371), `zvariant` (RUSTSEC-2026-0370), `zvariant_derive` (RUSTSEC-2026-0372) — no mantenidas; `glib 0.18.5` (RUSTSEC-2024-0429, unsound) — sólo para GTK en Linux, no se compila en Windows. | `cargo audit` | Sin parche upstream. Vigilar. |
| F-17 | Informativa | **Dependencias npm**: `pnpm audit` → 0 vulnerabilidades conocidas (prod y dev). Scripts `postinstall` detectados: sólo `esbuild` (estándar). Instalado con `--ignore-scripts`. | `apps/settings/pnpm-lock.yaml` | Correcto. |
| F-18 | Informativa | **Sin binarios**: no hay `.exe`, `.dll`, `.msi` ni `.zip` en el repositorio. Los únicos ejecutables son scripts `.py`/`.ps1` y el propio código. | `git ls-files` | Correcto. |
| F-19 | Informativa | **Sin ofuscación**: no hay `eval`, `atob`, cadenas base64 largas ni `fromCharCode` en código de producción. Los `new Function` están sólo en tests (`apps/settings/tests/`). | búsqueda por patrones | Correcto. |
| F-20 | Informativa | **Frontend**: CSP `default-src 'self'`, sin recursos remotos, sin `fetch` externo en `apps/settings/src`. Los enlaces a GitHub se validan con `is_release_page`. | `tauri.conf.json`, `main.rs` | Correcto. |
| F-21 | Informativa | **Verificación de firma**: el actualizador de Tauri usa **minisign** con clave pública embebida. La confianza depende de quien custodie la clave privada (el autor original). | `tauri.conf.json` (`plugins.updater.pubkey`) | Con el actualizador desactivado en JAYU, no aplica. |

---

## 4. Conexiones externas (inventario)

| Destino | Cuándo | Qué se envía | Estado en JAYU |
|---|---|---|---|
| `github.com/NobodyNot543/Norbanner/releases/latest/download/latest.json` | Comprobación de actualizaciones | Petición HTTP normal (versión instalada) | **Desactivado por defecto** (P2). |
| `ipapi.co`, `ipinfo.io` | Clima sin ciudad configurada | **IP pública** del equipo | **Desactivado** (P3). |
| `api.open-meteo.com`, `geocoding-api.open-meteo.com` | Clima (con ciudad configurada) | Coordenadas o nombre de ciudad | Activo sólo si el clima está activado. |
| `lrclib.net` | Letras sincronizadas | — | **Eliminado** (fase 2). |
| `unison.betterlyrics.org`, `api.betterlyrics.org` | Letras (respaldo) | — | **Eliminado** (fase 2). |
| `go.microsoft.com/fwlink/...` | Instalador: WebView2, si falta | Nada (descarga) | Conservado y justificado (F-06, ver §10). |
| `www.google.com/search` | Lanzador, búsqueda web (acción del usuario) | Término buscado | Sólo por acción del usuario. |

Los enlaces a `github.com` dentro de la interfaz (repositorio, notas de versión) sólo se abren en el navegador cuando el usuario hace clic.

---

## 5. Cambios aplicados (fork JAYU-OS-NATIVE, sin commit)

| ID | Archivo | Cambio |
|---|---|---|
| P1 | `apps/settings/src-tauri/installer/hooks.nsh` | Se elimina `--autostart on` y el `RunAsUser` tras instalar (F-01, F-02). |
| P1 | `apps/settings/src-tauri/installer/installer.nsi` | `MUI_FINISHPAGE_RUN_NOTCHECKED`: la casilla "ejecutar" queda desmarcada (F-02). |
| P2 | `crates/norbanner-config/src/lib.rs` | `check_updates` pasa de `true` a `false` (F-03). |
| P3 | `apps/shell/src/weather.rs` | Constante `AUTO_LOCATION = false`; `auto_location()` devuelve error explícito sin hacer peticiones (F-04). |
| P4 | `Cargo.lock` | Actualizaciones de parche: `serde_json` 1.0.154→1.0.157, `url` 2.5.8→2.5.9, `cookie` 0.18.2→0.18.4, `form_urlencoded` 1.2.2→1.2.3, `serde`/`serde_core`/`serde_derive` 1.0.229→1.0.230, `pin-project-lite` 0.2.17→0.2.19 (F-15). |

**Resultado de `cargo audit` tras P4:** 0 vulnerabilidades conocidas; 6 avisos sin corrección (F-16).

Los cambios P1 y P3 se han verificado sólo a nivel sintáctico (`rustfmt --emit stdout`). Ver §6.

---

## 6. Verificación realizada y no realizada

**Realizado (en Linux):**
- `cargo test -p norbanner-core -p norbanner-config -p norbanner-theme` → **50/50 pruebas pasan** (8 + 38 + 4), antes y después de P2 y P4.
- `rustfmt --edition 2024` sobre `weather.rs` y `config/lib.rs`: parseo correcto.
- `cargo audit` (base RustSec consultada el 2026-12-15): 0 vulnerabilidades conocidas tras P4.
- `pnpm install --frozen-lockfile --ignore-scripts` + `pnpm audit`: 0 vulnerabilidades.

**NO realizado (bloqueado o pendiente):**
- **Compilación para Windows** (`cargo check/build` de `norbanner-shell`, `norbanner` y `norbanner-settings`). Motivo: el proxy bloquea `static.rust-lang.org` (no se puede añadir `x86_64-pc-windows-gnu`/`-msvc`), y `windows-future` no compila en Linux. **Los cambios P1 y P3 no están compilados en Windows.**
- **Pruebas unitarias de los crates Windows** (`#[ignore]` la mayoría, requieren Windows).
- **Instalador NSIS**: no se ha compilado ni probado. Los cambios de `hooks.nsh` e `installer.nsi` son de bajo riesgo pero hay que validarlos.
- **Pruebas dinámicas** en VM: captura de red, Procmon, comprobación de que no se crean claves Run, verificación de restauración de la barra de tareas.
- **Firma de binarios**: no aplica, no se han generado binarios.

---

## 7. Riesgos residuales

1. **Hook de teclado global** (F-07): riesgo inherente a un shell que captura atajos. Debe comprobarse en VM con Procmon/ETW que no escribe ni envía nada.
2. **Código unsafe** (F-12) sin revisión completa.
3. **Letras en línea** (F-05): mientras estén activas, envían la canción que escuchas a terceros.
4. **Avisos de dependencias sin parche** (F-16).
5. **Cadena de confianza del autor** (F-21 y F-14): si se usa el actualizador o los workflows de release del autor, se confía en su clave y sus secretos. En JAYU deben estar desactivados.
6. **Modelo de la interfaz**: sustituye la barra de tareas de Windows. Si el proceso falla, el "guardián" (`guard.rs`) restaura la barra; esa restauración **no está probada** aquí.

---

## 8. Recomendaciones antes de la Fase 2

1. **Interruptor de consentimiento de letras en Ajustes** (hoy sólo se activa editando `dashboard.lyrics_online_consent`). Las letras locales `.lrc` no requieren red.
2. **Verificar WebView2** con un bootstrapper empaquetado y comprobar su firma, o aceptar el riesgo por ser dominio oficial.
3. **Fijar las acciones de CI** por SHA y **no** heredar secretos de firma del autor.
4. Compilar en un **runner Windows** o en una VM con Rust (`stable`, pin 1.97) y ejecutar `cargo test --workspace` completo.
5. Ejecutar la prueba dinámica en VM (Procmon + red + registro) **antes** de cualquier instalación en el Windows principal.
6. Renombrar el producto y la marca solo **después** de compilar (Fase 3), manteniendo la atribución MIT.

---

## 9. Autorización

Según tu instrucción: **no se instala la interfaz en el Windows principal.** Esta auditoría no ha ejecutado nada en tu equipo. La instalación en el Windows principal queda bloqueada hasta que se superen las pruebas de seguridad y estabilidad **y** tú lo autorices por escrito.

---

*Auditoría estática y dirigida, realizada sin ejecutar binarios. Los hallazgos describen lo observado en el código del commit indicado; no sustituyen una auditoría profesional ni un análisis dinámico.*

## 10. Fase 2 — compilación, endurecimiento y pruebas

Fecha: 2026-12-15. Base: commit `815425e3` (Release 0.1.87) del fork. Esta sección documenta los cambios de fase 2 y lo que se ha verificado realmente. Ningún resultado de compilación para Windows se ha comprobado en este entorno: la verificación de Windows se hará en GitHub Actions.

### 10.1 Conexiones externas eliminadas o neutralizadas

| Cambio | Archivo | Efecto |
|---|---|---|
| Búsqueda de letras eliminada (lrclib, unison.betterlyrics, api.betterlyrics) | `apps/shell/src/lyrics.rs` | `Fetcher` es un stub: `start` devuelve `Some`, `get` devuelve `Some(None)`, sin hilo ni red. Se conserva el helper WinHTTP solo para el tiempo (weather). |
| Textos de la isla de letras actualizados | `apps/settings/src/i18n/*.json` (8 idiomas) | Indican que el fork no busca letras en línea. JSON validado. |
| Párrafo de privacidad de letras | `README.md`, `README.es.md` | Describe el comportamiento real. |
| Endpoints del actualizador vaciados | `apps/settings/src-tauri/tauri.conf.json` (`endpoints: []`, clave pública conservada) | Sin comprobación de actualizaciones contra GitHub. |
| Artefactos del actualizador desactivados | `apps/settings/src-tauri/tauri.bundle.conf.json` (`createUpdaterArtifacts: false`) | No se generan `latest.json` ni firmas de actualización. |
| Comprobación de actualizaciones desactivada por defecto | `crates/norbanner-config/src/lib.rs` (`check_updates = false`) | Test `fresh_install_makes_no_update_check`. |
| Ubicación automática para el tiempo desactivada | `apps/shell/src/weather.rs` (`AUTO_LOCATION = false`) | Solo se consulta Open-Meteo con una ciudad escrita por el usuario. |

Pendiente de decisión y documentado como excepción: la descarga del bootstrapper de WebView2 (`go.microsoft.com/fwlink`, sin hash, F-06). Solo se ejecuta si falta WebView2. Recomendado para una fase posterior: empaquetar el bootstrapper con verificación de firma.

### 10.2 Avisos de mantenimiento pendientes (cargo audit: 0 vulnerabilidades RUSTSEC, 6 avisos de mantenimiento)

Alcance real medido con `cargo metadata --filter-platform x86_64-pc-windows-msvc` (296 paquetes):

| Aviso | Crate | Tipo | ¿En el grafo de Windows? | Severidad para JAYU en Windows |
|---|---|---|---|---|
| RUSTSEC-2026-0543 | chrono 0.4.45 | Retirado / mantenimiento | **Sí** (vía serde_with) | Baja-media. Sin corrección disponible hoy. Vigilar actualizaciones. |
| RUSTSEC-2024-0370 | proc-macro-error 1.0.4 | Retirado | No (glib-macros, GTK en Linux) | Ninguna en Windows. |
| RUSTSEC-2026-0371 | zbus_names 4.3.5 | Mantenimiento | No (zbus vía single-instance en Linux) | Ninguna en Windows. |
| RUSTSEC-2026-0370 | zvariant 5.15.1 | Mantenimiento | No | Ninguna en Windows. |
| RUSTSEC-2026-0372 | zvariant_derive 5.15.1 | Mantenimiento | No | Ninguna en Windows. |
| RUSTSEC-2024-0429 | glib 0.18.5 | Unsound (sin corrección directa) | No (GTK, Linux) | Ninguna en Windows. |

### 10.3 Flujo de compilación y dependencias fijadas

- Workflow nuevo: `.github/workflows/build-windows-x64.yml`. Sin secretos, sin firma, sin publicación; `permissions: contents: read`; `persist-credentials: false`; `--locked` y `--frozen-lockfile`; `pnpm install --ignore-scripts`.
- Acciones fijadas por SHA de commit (versiones verificadas con `git ls-remote`):
  - `actions/checkout` v4.4.0 = `11d5960a326750d5838078e36cf38b85af677262`
  - `pnpm/action-setup` v4.4.0 = `fc06bc1257f339d1d5d8b3a19a8cae5388b55320`
  - `actions/setup-node` v4.4.0 = `49933ea5288caeca8642d1e84afbd3f7d6820020`
  - `actions/upload-artifact` v4.6.2 = `ea165f8d65b6e75b540449e92b4886f43607fa02`
- Eliminados del fork (superficie de firma y publicación, no necesaria para compilar): `.github/workflows/ci.yml` y `release.yml` originales (SignPath y secretos de firma de Tauri), `.signpath/`, scripts de firma y antivirus (`Assert-Authenticode.ps1`, `Get-ReleaseSigningMode.ps1`, `Test-CodeSigning.ps1`, `Assert-ReleaseAntivirus.ps1`, `Test-ReleaseAntivirus.ps1`), `.claude/`, `.agents/`, `skills-lock.json` (configuración de agentes del upstream).
- Conservado y revisado: `scripts/build-installer.ps1` (compila, copia y empaqueta; sin descargas ocultas; la firma solo se activa si existe una clave en el entorno del usuario). `build-installer.ps1` no se ejecuta en el workflow.
- El instalador NSIS (`pnpm tauri build`) descarga herramientas NSIS desde GitHub; no está en el workflow de fase 2 y queda documentado como opcional en `BUILD.md`.

### 10.4 Verificado en este entorno (Linux)

- `cargo fmt --all --check`: sin diferencias.
- `cargo test -p norbanner-config`: 9 pruebas, 0 fallos (incluye la nueva `fresh_install_makes_no_update_check`).
- `pnpm test` en `apps/settings`: 7 pruebas, 0 fallos.
- `pnpm build` en `apps/settings`: correcto (Vite + tsc).
- `rustfmt --check` sobre `lyrics.rs` y `weather.rs`: correcto (sin compilar, porque son código Windows).
- Validación de JSON: i18n y `tauri.conf.json` / `tauri.bundle.conf.json`.
- Validación de sintaxis YAML del workflow.
- Inventario de licencias: `THIRD_PARTY_LICENSES.md` (290 crates de Rust para Windows x64 y 33 paquetes npm). Todos los crates tienen licencia declarada.

### 10.5 NO verificado (pendiente de GitHub Actions)

- Compilación de `norbanner` y `norbanner-settings` para `x86_64-pc-windows-msvc`. El destino Windows no se pudo añadir en este entorno (el proxy bloquea `static.rust-lang.org`), y `windows-future` no compila en Linux. Por tanto, `clippy -D warnings` sobre los crates Windows **no** se ha ejecutado: el stub de `lyrics.rs` puede dar avisos de código no usado que hay que corregir en CI.
- Ejecución de `cargo test --workspace` completo (incluye crates Windows).
- Que el instalador NSIS sin el paso de letras funcione.
- Ejecución real de los `.exe` y pruebas en máquina virtual. No se ha instalado nada en el equipo principal.
- Hashes SHA-256 de los ejecutables: se generan en el workflow (`SHA256SUMS.txt`). Ninguno se ha calculado todavía en este entorno para binarios de Windows.

### 10.6 Riesgos residuales tras fase 2

1. `chrono` (aviso de mantenimiento) está en el grafo de Windows. Sin corrección disponible.
2. Bootstrapper de WebView2 descargado sin hash (F-06).
3. `unsafe` en FFI (F-12): revisión manual parcial.
4. Código Windows sin compilar aquí: el riesgo de errores de compilación se cierra solo con el workflow.
5. `subset-icons.py` (F-13) descarga una fuente sin hash; fuera de la compilación automática.

### 10.7 Autorización

Sigue vigente la restricción de fase 1: no instalar la interfaz en el equipo principal, no activar el arranque automático y no ejecutar código sin auditar en el sistema principal hasta que la prueba en máquina virtual lo autorice explícitamente.

