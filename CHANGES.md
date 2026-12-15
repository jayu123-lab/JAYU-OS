# Registro de cambios — JAYU OS (iteración de identidad y compilación)

## Compilación
- Workflow: el frontend se construye antes de cualquier comprobación Rust (`generate_context!` lee `dist/`). Antes, clippy y los tests se ejecutaban primero y fallarían.
- `rust-toolchain.toml`: fijado a `1.97.0` (antes `stable`). Nota: el entorno de desarrollo no puede descargar esa versión; se verificó con el `stable` local, que reporta la misma `rustc 1.97.0`.
- Paso nuevo del workflow: instalador NSIS (`pnpm tauri build --bundles nsis`). Su hash se incluye en `SHA256SUMS.txt`.

## Identidad (nombre visible, ejecutables, rutas y claves)
- Nombre de producto, título de ventana, publisher e identificador: `JAYU OS`, `com.jayu.os.settings`.
- Ejecutables: `jayu-os.exe` (shell) y `jayu-os-settings.exe` (ajustes), mediante `[[bin]]` en los `Cargo.toml`. Los nombres de paquete (`norbanner`, `norbanner-core`, …) no cambian.
- Rutas: `%APPDATA%\JAYU-OS`, `%LOCALAPPDATA%\JAYU-OS`; claves de registro `HKCU\Software\JAYU-OS`; mutex y tareas `JAYU-OS.*`; variable `JAYU_OS_CONFIG`.
- Sidecar del instalador: `binaries/jayu-os-<triple>.exe`.
- Lo que NO cambia a propósito: las cabeceras de copyright y atribuciones (`LICENSE`, README, BUILD.md, `THIRD_PARTY_LICENSES.md`), los nombres de crates internos, y los historiales (`CHANGELOG`, `SECURITY_AUDIT.md`).
- Consecuencia: una instalación de Norbanner original y JAYU OS no comparten configuración, claves ni ejecutable.

## Dependencias de servidores externos
- URLs del repositorio y de versiones apuntan ahora a `OWNER/JAYU-OS` (marcador explícito a sustituir).
- Título HTML de ajustes: `JAYU OS`.

## Pendiente (no hecho, no declarado como hecho)
- **Actualizador:** reescrito sobre firma Ed25519 propia y `jayu123-lab/JAYU-OS`. Falta generar la clave de publicación y pegar su parte pública en `RELEASE_PUBLIC_KEY` (`docs/UPDATES.md`); hasta entonces las actualizaciones están desactivadas. La instalación real sobre una versión anterior no se ha probado.
- **Fondos de pantalla:** la galería usa solo los tres originales autorizados por el manifiesto (`02`, `04`, `08`), a resolución completa, con miniaturas de `assets/wallpapers/previews/`. Los marcados `review` (03, 05, 06) y `blocked` (01, 07) no se incluyen en ninguna compilación. La licencia de cada imagen sigue pendiente de confirmar.
- **ORION AI HUB:** solo diseño (`docs/ORION-AI-HUB.md`). Sin adaptadores implementados.
- **Coste de NVIDIA NIM:** no verificado. Bloqueado como `paid` hasta confirmarlo.
- **Autoarranque, restauración del escritorio y recuperación:** ya existen en el código heredado (tarea programada, `--restore`, proceso vigilante). No se han revisado de nuevo tras el cambio de nombre en una máquina Windows.
- **Compilación para Windows:** no verificada en este entorno. Verificación solo en GitHub Actions.

## Iteración 4 — referencias finales, logotipo, actualizador e instalador

- `apps/shell/build.rs`: identidad del manifiesto corregida (`JAYU-OS.Shell`, antes `NobodyNot543.JAYU OS`). Icono `assets/brand/jayu-os.ico`.
- Logotipo nuevo generado desde cero (`scripts/generate_brand.py`): `assets/brand/jayu-os-1024.png`, `jayu-os-256.png`, `jayu-os.ico` (16/32/48/256). Icono de Tauri (`apps/settings/src-tauri/icons/icon.ico`) reemplazado. Eliminados los archivos `norbanner-*` y los scripts `make_icon.py` / `icon_preview.py` que dependían de ese arte.
- `scripts/build-installer.ps1`: eliminada la búsqueda de `%USERPROFILE%\.tauri\norbanner.key`. La clave solo llega por la variable de entorno `TAURI_SIGNING_PRIVATE_KEY`.
- Enlaces de descarga de los tres README apuntan a `OWNER/JAYU-OS/releases/.../JAYU-OS-Setup.exe` (marcador a sustituir).
- Workflow: el instalador se copia como `JAYU-OS-Setup.exe` (Tauri generaría un nombre con espacios). Hashes de ejecutables e instalador en `SHA256SUMS.txt`.
- Verificadas contra las etiquetas remotas las cuatro acciones fijadas: `actions/checkout` v4.4.0, `pnpm/action-setup` v4.4.0, `actions/setup-node` v4.4.0 y `actions/upload-artifact` v4.6.2 (SHA coincidentes).
- Actualizador: la clave pública original se ha vaciado de `tauri.conf.json`. Los endpoints ya estaban vacíos. Con ambos vacíos, el plugin no puede verificar firmas ni descargar, así que no instala nada. **No probado**: si el plugin fallara al arrancar con una clave vacía, la alternativa es retirar `tauri-plugin-updater` del `main.rs`.
- Rust 1.97.0 y dependencias: no compilable aquí para Windows. Solo verificado el formato y las pruebas de los crates portables.

## Estado tras esta iteración (sin verificar en Windows)
- Compilación, instalador y hashes: dependen de la ejecución del workflow. No hay artefactos generados todavía.
- Fondos de pantalla: sin confirmación de licencia.
- Ventanas, GPU, tres monitores, autoarranque, restauración y vigilante: código heredado, no revisado de nuevo en Windows.

## Iteración 5 — ORION CORE (diseño) y actualizador desactivado en código

- Actualizador: `UPDATER_ENABLED = false` en `main.rs`. Las tres rutas que podían tocar el actualizador salen al inicio sin llamarlo. El plugin `tauri-plugin-updater` ya no se registra y se elimina el bloque `plugins` de `tauri.conf.json`. La arquitectura se conserva. Procedimiento para activarlo: `docs/UPDATES.md`.
- Motivo: sin clave propia, el plugin no debe inicializarse con una clave vacía. Quitarlo del arranque elimina ese riesgo.
- **No compilado para Windows.** `cargo fmt` pasa; los crates Windows no se compilan aquí.
- Documentación: `docs/ORION-CORE.md` (orquestación, memoria, seguridad y límites; diseño) y `ROADMAP.md` actualizado, incluida la inteligencia colectiva multimodelo, solo documentada.
- Prioridad declarada: compilar, ejecutar y corregir errores reales en GitHub Actions.
