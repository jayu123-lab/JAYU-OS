# BUILD — JAYU OS — ORION Edition

## 1. Compilación automática (recomendada): GitHub Actions, Windows x64

El workflow `.github/workflows/build-windows-x64.yml` compila y prueba en un runner `windows-2025` aislado.

1. Crea un repositorio **privado** nuevo (no uses el repositorio público del upstream).
2. Sube el contenido de este ZIP (incluido `.github/`).
3. Ve a **Actions → build-windows-x64 → Run workflow**.
4. Al terminar, descarga el artefacto `jayu-os-orion-win-x64`. Contiene:
   - `jayu-os.exe` (shell)
   - `jayu-os-settings.exe` (ajustes)
   - `JAYU-OS-Setup.exe` (instalador NSIS)
   - `SHA256SUMS.txt`

Verifica los hashes en tu equipo con PowerShell:

```powershell
Get-FileHash .\jayu-os.exe -Algorithm SHA256
Get-FileHash .\jayu-os-settings.exe -Algorithm SHA256
```

Compara los valores con `SHA256SUMS.txt`.

El workflow no usa secretos, no firma los binarios y no publica nada. Solo tiene permiso de lectura sobre el repositorio.

## 1b. Antes de compilar: sustituir el marcador OWNER (y regenerar el logotipo si quieres otro)

El logotipo se genera con `python3 scripts/generate_brand.py` (Pillow, DejaVu Sans Bold). Es arte nuevo, no del proyecto original.

Las URLs de "ver versiones" y de repositorio usan el marcador `OWNER/JAYU-OS` (`apps/settings/src-tauri/src/main.rs` y `tauri.bundle.conf.json`). Sustitúyelo por tu usuario de GitHub. No se ha elegido ningún nombre por ti.

## 2. Pasos que ejecuta el workflow

1. `pnpm install --frozen-lockfile --ignore-scripts`, `pnpm test` y `pnpm build` en `apps/settings` (antes de cualquier comprobación Rust: `generate_context!` necesita `dist/`)
2. `cargo fmt --all --check`
3. `cargo clippy --workspace --all-targets --locked -- -D warnings`
4. `cargo test --workspace --locked`
5. `cargo build --release --locked -p norbanner` y `-p norbanner-settings`
6. Instalador NSIS: copia `jayu-os.exe` a `apps/settings/src-tauri/binaries/jayu-os-x86_64-pc-windows-msvc.exe` (sidecar) y ejecuta `pnpm tauri build --bundles nsis --config src-tauri/tauri.bundle.conf.json` (sin clave de firma: `createUpdaterArtifacts` está en `false`)
7. SHA-256 de ejecutables e instalador y subida del artefacto

Si cualquier paso falla, el artefacto no se genera. Revisa el log del paso fallido: es la fuente de verdad, no este documento.

## 3. Compilación local (opcional, Windows 10/11 x64)

Requisitos:

1. **Rust 1.97.0** con rustup (<https://rustup.rs>). No hace falta instalar esa versión a mano: `rust-toolchain.toml` (`channel = "1.97.0"`, con `rustfmt` y `clippy`) hace que rustup la descargue la primera vez que ejecutes `cargo` dentro del repositorio. El host por defecto debe ser `x86_64-pc-windows-msvc` (la opción por defecto de rustup en Windows; no elijas la variante `gnu`).
2. **Visual Studio Build Tools 2022 con la carga de trabajo C++** (ver el apartado siguiente). Es necesario para el enlazador `link.exe` del toolchain MSVC.
3. **Node.js 24** y **pnpm 11** (`npm install -g pnpm@11`).
4. **WebView2 Runtime**: solo para ejecutar la app, no para compilarla. Windows 11 lo trae de serie; en Windows 10 el instalador NSIS lo descarga si falta.

### Visual Studio Build Tools (C++), no Visual Studio Code

Visual Studio Code es un editor y **no sirve** para compilar: no incluye el compilador ni el enlazador de MSVC. Lo que necesitas son las **Build Tools de Visual Studio 2022** (<https://visualstudio.microsoft.com/visual-cpp-build-tools/>) o Visual Studio Community 2022 con la misma carga de trabajo.

En el instalador de Visual Studio:

- Marca la carga de trabajo **«Desarrollo para el escritorio con C++»** (`Microsoft.VisualStudio.Workload.VCTools`).
- En **Componentes individuales**, comprueba que están seleccionados:
  - **MSVC v143 - VS 2022 C++ x64/x86 build tools** (`Microsoft.VisualStudio.Component.VC.Tools.x86.x64`).
  - **Windows 11 SDK** o **Windows 10 SDK** (aporta las librerías del sistema que enlaza Rust).

Para comprobar que la instalación está completa, en PowerShell:

```powershell
& "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
```

Si no devuelve ninguna ruta, el componente MSVC no está instalado. En GitHub Actions no hace falta nada de esto: el runner `windows-2025` ya trae Visual Studio con C++ en su imagen y el workflow no lo instala.

### Comandos de compilación

Comprueba primero las versiones y el toolchain:

```powershell
rustup show
cargo --version    # cargo 1.97.0
node --version     # v24.x
pnpm --version     # 11.x
```

Después:

```powershell
cargo build --release --locked -p norbanner
cd apps\settings
pnpm install --frozen-lockfile --ignore-scripts
pnpm test
pnpm build
cd ..\..
cargo build --release --locked -p norbanner-settings
```

El orden importa: `norbanner-settings` embebe `apps/settings/dist` en tiempo de compilación (`tauri::generate_context!`), así que `pnpm build` debe ejecutarse antes de su `cargo build`.

Ejecuta estas compilaciones solo en una máquina virtual o en un equipo de pruebas, no en el equipo principal.

## 4. Instalador NSIS (opcional, fase posterior)

El workflow ya genera el instalador (paso 6 de la sección 2), así que esta sección es solo para generarlo en local. `scripts/build-installer.ps1` copia `jayu-os.exe` como sidecar en `apps/settings/src-tauri/binaries/` y ejecuta `pnpm tauri build`, que descarga las herramientas de NSIS desde GitHub. Ejecútalo en una máquina virtual y revisa antes el contenido de `apps/settings/src-tauri/installer/`.

## 5. Pruebas

- Rust: `cargo test --workspace --locked` (en Windows, en CI).
- Frontend: `pnpm test` en `apps/settings` (7 pruebas).
- Formato: `cargo fmt --all --check`.

Las pruebas que dependen de Windows (WinHTTP, shell, lyrics stub, weather) solo se ejecutan en CI.

## 6. Licencias y atribuciones

- `LICENSE`: MIT, con la atribución original de Muelle contributors y Norbanner contributors. Se conserva sin cambios.
- `THIRD_PARTY_LICENSES.md`: inventario de dependencias Rust (Windows x64) y npm con sus licencias.
