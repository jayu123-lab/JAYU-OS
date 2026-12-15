# Actualizaciones de JAYU OS — estado y procedimiento

## Estado actual
- El actualizador está **desactivado**: `UPDATER_ENABLED = false` en `apps/settings/src-tauri/src/main.rs`.
- El plugin `tauri-plugin-updater` **no está registrado**. No hay clave pública ni endpoints en `tauri.conf.json`.
- Ninguna función llama a `app.updater()` mientras la constante sea `false`. Nada se descarga ni se instala.
- La arquitectura (`check_update`, `install_update`, `update_in_background`) se conserva para el actualizador propio.

## Requisitos antes de activarlo
1. Repositorio de releases propio (GitHub Releases) con su URL en `tauri.conf.json`.
2. Par de claves de firma **generado por el propietario**, fuera del repositorio:
   ```powershell
   pnpm tauri signer generate -w "$env:USERPROFILE\.jayu-os\updater.key"
   ```
   La contraseña la elige el propietario. La clave privada nunca va al código fuente, al ZIP ni al repositorio.
3. Clave pública en `plugins.updater.pubkey`, y el plugin registrado de nuevo en `main.rs`.
4. La clave privada, si se usa CI, va como secreto del repositorio privado (`TAURI_SIGNING_PRIVATE_KEY`). Decisión del propietario.
5. Cambiar `UPDATER_ENABLED` a `true` solo después de probar una actualización real en una máquina virtual.

## Requisitos de seguridad del actualizador (objetivo)
- Verificación de firma minisign antes de instalar (el plugin la exige).
- Verificación SHA-256 de cada artefacto publicado.
- Sin instalación automática: la opción por defecto es avisar.
- Conservación de la configuración del usuario y copia de la versión anterior para restaurarla.
- Historial de versiones y registro de cada instalación.
