# BUILD — JAYU OS — ORION Edition

## 1. Compilación automática (recomendada): GitHub Actions, Windows x64

El workflow `.github/workflows/build-windows-x64.yml` compila y prueba en un runner `windows-2025` aislado.

1. Crea un repositorio **privado** nuevo (no uses el repositorio público del upstream).
2. Sube el contenido de este ZIP (incluido `.github/`).
3. Ve a **Actions → build-windows-x64 → Run workflow** y elige en "Use workflow from" la rama que quieras compilar. El workflow no se lanza solo en ramas de desarrollo: solo a mano (`workflow_dispatch`) o con un push a `main`.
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

## 1b. Antes de compilar: logotipo (opcional)

El logotipo se genera con `python3 scripts/generate_brand.py` (Pillow, DejaVu Sans Bold). Es arte nuevo, no del proyecto original.

Las URLs de "ver versiones" y de repositorio ya apuntan a `jayu123-lab/JAYU-OS` (`apps/settings/src-tauri/src/main.rs`). No hace falta sustituir ningún marcador.

## 2. Pasos que ejecuta el workflow

1. `pnpm install --frozen-lockfile --ignore-scripts`, `pnpm test` y `pnpm build` en `apps/settings` (antes de cualquier comprobación Rust: `generate_context!` necesita `dist/`)
2. `cargo fmt --all --check`
3. `cargo clippy --workspace --all-targets --locked -- -D warnings`
4. `cargo test --workspace --locked`
5. `cargo build --release --locked -p norbanner` y `-p norbanner-settings`
6. Instalador NSIS con `pnpm tauri build --bundles nsis` (sin clave de firma: `createUpdaterArtifacts` está en `false`)
7. SHA-256 de ejecutables e instalador y subida del artefacto

Si cualquier paso falla, el artefacto no se genera. Revisa el log del paso fallido: es la fuente de verdad, no este documento.

## 3. Compilación local (opcional, Windows 10/11 x64)

Requisitos: Rust 1.97.0 (fijado en `rust-toolchain.toml`), target `x86_64-pc-windows-msvc`, Node.js 24 y pnpm 11.

Lo que sí hace falta de Visual Studio es el enlazador MSVC, que viene con las **Build Tools de Visual Studio 2022**, carga de trabajo **"Desarrollo para el escritorio con C++"** (`Microsoft.VisualStudio.Workload.VCTools`). Sin ella `cargo build` falla con `link.exe not found`. **Visual Studio Code no es necesario** para compilar.

```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Comprueba que existe el enlazador con `where.exe link`.

```powershell
cargo build --release --locked -p norbanner
cd apps\settings
pnpm install --frozen-lockfile --ignore-scripts
pnpm test
pnpm build
cd ..\..
cargo build --release --locked -p norbanner-settings
```

Ejecuta estas compilaciones solo en una máquina virtual o en un equipo de pruebas, no en el equipo principal.

## 4. Instalador NSIS en local (opcional)

El instalador `JAYU-OS-Setup.exe` sí se genera en el workflow (paso 6 de la sección 2). Para generarlo en tu equipo, `pnpm tauri build --bundles nsis --config src-tauri/tauri.bundle.conf.json` descarga las herramientas de NSIS desde GitHub. Ejecútalo en una máquina virtual y revisa antes el contenido de `apps/settings/src-tauri/installer/`.

## 5. Pruebas

- Rust: `cargo test --workspace --locked` (en Windows, en CI).
- Frontend: `pnpm test` en `apps/settings` (7 pruebas).
- Formato: `cargo fmt --all --check`.

Las pruebas que dependen de Windows (WinHTTP, shell, lyrics stub, weather) solo se ejecutan en CI.

## 6. Licencias y atribuciones

- `LICENSE`: MIT, con la atribución original de Muelle contributors y Norbanner contributors. Se conserva sin cambios.
- `THIRD_PARTY_LICENSES.md`: inventario de dependencias Rust (Windows x64) y npm con sus licencias.
