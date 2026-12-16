# ORION AI HUB — documento de continuidad

Estado a 16/12/2026, 15:00. Sirve para retomar el trabajo sin perder contexto.

## Ubicación

- Repositorio privado: `jayu123-lab/JAYU-OS`.
- Rama estable (NO tocar): `feature/orion-desktop-v0.2` @ `2f46103`, clon en `C:\Users\User\JAYU-OS`.
- Rama de trabajo: `feature/orion-ai-hub`, worktree en `C:\Users\User\JAYU-OS-ai-hub`.
- Commits de la rama (desde `2f46103`):
  `cb7bee1` app inicial → `1955e9b` correcciones revisión 1 → `fa92612` revisión 2 →
  `888f7cf` revisión 3 → `3ff2b99` carreras de parada → `51e3f1a` ciclo de vida desacoplado.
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
| OpenCode | Habilitado con bloqueos | Solo modelos con todos los precios a 0 Y límite de salida declarado, autorizados por el propietario; herramientas denegadas; sin sustitución automática de servidor. Sin probar con mensaje real. |
| Codex | Bloqueado | `unified_exec` sigue activa en codex-cli 0.177.3 y no se puede desactivar por vías oficiales. |
| GPT | Bloqueado salvo declaración | El uso puede consumir plan o créditos; requiere que el propietario declare "sin créditos comprados". No probado con cuenta real. |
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

## Pasos restantes

1. Prueba práctica del propietario con un perfil nuevo (ver `apps/orion/README.md`).
2. Siguiente fase (con autorización): re-auditar los bloqueos, retirar el de sustitución
   automática si se diseña un permiso de arranque revocable, y revisar Codex/GPT/Gemini.

## Incidentes registrados

- Un escritor ejecutó una vez `taskkill /IM opencode.exe /F` (cierre global por nombre). No se repitió.
- Una comprobación regeneró 3 esquemas de `apps/settings`; restaurados, nunca llegaron a un commit.
- Una prueba manual abrió una pestaña local (`127.0.0.1`) en el Chrome del propietario.
