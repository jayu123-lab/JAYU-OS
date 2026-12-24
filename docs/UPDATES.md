# Actualizaciones de JAYU OS — estado y procedimiento

## Estado actual
- Las actualizaciones vienen solo de `jayu123-lab/JAYU-OS` (GitHub Releases).
- La clave pública de publicación (`RELEASE_PUBLIC_KEY` en
  `apps/settings/src-tauri/src/updater.rs`) está **vacía**. Mientras lo esté:
  no sale ninguna petición de red y las comprobaciones devuelven un error, nunca
  "actualizado".
- `tauri-plugin-updater` ya no se usa. Nada depende de los servidores de Norbanner.
- La instalación automática es opcional (`auto_update` en la configuración).
  Si está desactivada, solo se avisa y el usuario decide.

## Verificación antes de instalar
1. `manifest.json` lleva una firma Ed25519 válida (`manifest.json.sig`) hecha con la
   clave privada de publicación. Solo la clave pública va en el programa.
2. El manifiesto es del mismo tag de la release, su canal es `stable` y nombra
   exactamente un instalador `-setup.exe` con nombre de archivo seguro.
3. El tamaño y el SHA-256 del instalador coinciden con el manifiesto antes de ejecutarlo.

## Clave de publicación (una vez, en tu máquina; nunca en el repositorio)
La clave privada es una semilla de 32 bytes escrita como 64 dígitos hexadecimales,
guardada fuera del repositorio, por ejemplo en `C:\Users\<tú>\jayu-release-key.txt`.
No la subas a GitHub, no la pongas en un ZIP ni en un artefacto.

Genérala con cualquier herramienta que escriba 32 bytes aleatorios en hexadecimal, por ejemplo en PowerShell:

    -join ((1..32) | ForEach-Object { '{0:x2}' -f (Get-Random -Maximum 256) }) | Set-Content C:\Users\<tú>\jayu-release-key.txt

Después obtén la clave pública y pégala en `RELEASE_PUBLIC_KEY`:

    cargo run -p norbanner-update --bin sign-release -- public C:\Users\<tú>\jayu-release-key.txt

## Publicar una versión
1. Compila el instalador (artefacto de CI `jayu-os-orion-win-x64`, archivo `*-setup.exe`).
2. Crea `manifest.json` con el nombre que GitHub publicará (los espacios pasan a puntos):

       cargo run -p norbanner-update --bin sign-release -- manifest 0.1.88 <instalador.exe> manifest.json

3. Fírmalo:

       cargo run -p norbanner-update --bin sign-release -- sign C:\Users\<tú>\jayu-release-key.txt manifest.json manifest.json.sig

4. Crea el tag `v0.1.88` y la release con el instalador, `manifest.json` y
   `manifest.json.sig`. La versión debe ser **mayor** que la instalada: la versión
   actual del código es `0.1.87`, así que la primera release debe ser al menos `0.1.88`.

## Repositorio privado
Mientras el repositorio sea privado, la app necesita un token de solo lectura.
Ejecuta una vez `scripts/store-update-token.ps1` en el PC: cifra el token para tu
cuenta de Windows. El token nunca va al repositorio ni al chat.

## Copia de seguridad y recuperación
Antes de instalar se copia la carpeta de datos `%APPDATA%\JAYU OS` a
`%APPDATA%\JAYU OS-update\backup`. Si el instalador falla, la copia se restaura.
Si el proceso se interrumpe a mitad, el siguiente arranque de Ajustes la restaura.
Al terminar bien, la copia se borra.

## Pendiente (no implementado aún)
- Historial de versiones y registro de cada instalación.
- Prueba física de la instalación real sobre una versión instalada: comprobar que
  el instalador NSIS, en modo silencioso, no cierra el propio proceso que lo lanza
  (la comprobación `CheckIfAppIsRunning` de la plantilla no está verificada).
