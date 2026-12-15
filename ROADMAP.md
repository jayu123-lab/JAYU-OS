# ROADMAP — JAYU OS — ORION Intelligence

Este documento es **solo planificación**. Ninguna de estas capacidades está implementada en la fase 2. Su función es que las decisiones de arquitectura actuales no bloqueen las futuras.

## Principios de arquitectura (vinculantes)

1. **Local primero.** Estado, memoria y registros viven en el equipo. Un servicio externo es un adaptador opcional, nunca un requisito.
2. **Permisos explícitos.** Toda acción sensible (enviar correo, comprar, borrar, tocar ventanas o procesos ajenos) pasa por una puerta de permiso concedida por el usuario en el chat o en la interfaz, nunca por contenido observado.
3. **Registro de actividad.** Cada acción del asistente queda registrada (qué, cuándo, con qué permiso, resultado). El registro no se puede desactivar desde el propio asistente.
4. **Sin arranque automático por defecto.** Cualquier autoarranque es una opción explícita del usuario.
5. **Adaptadores modulares.** Cada integración (Gemini, Google Calendar, correo, GitHub, Cloudflare, MCP) es un módulo con interfaz propia, con permisos y credenciales aislados.
6. **Credenciales fuera del código.** Almacenamiento seguro del sistema (DPAPI / Credential Manager); nunca en archivos del repositorio ni en registros.
7. **Sin instalaciones ni ejecución indiscriminadas.** El asistente puede ampliar sus herramientas, pero no instala dependencias ni ejecuta código sin una aprobación concreta.
8. **La interfaz original se conserva.** Animaciones, transiciones, barra de tareas y widgets de Norbanner son la base; la personalización visual es una fase posterior.

## Requisitos funcionales futuros (sin implementar)

### Modelo y voz
- Integración con la **API de Gemini**, priorizando el nivel gratuito, detrás de un adaptador de proveedor de modelos (intercambiable).
- Conversación natural en **español** por voz.
- **Palabra de activación** "Oye, ORION" con procesamiento local del audio de escucha.
- Respuestas por voz y por texto, con la misma lógica de permisos.

### Memoria y contexto
- Memoria persistente local (hechos, preferencias y tareas), con posibilidad de consultar, corregir y borrar.
- Separación clara entre memoria del usuario, memoria de proyectos y contexto temporal.

### Control del sistema
- Control inteligente de Windows y de **tres monitores** (posición de ventanas, escritorios, perfiles de diseño).
- Interpretación de pantalla **solo con autorización** explícita y visible, y solo sobre la ventana o región indicada.
- Monitorización de **vulnerabilidades**, procesos sospechosos y **conexiones de red sospechosas**, en modo de solo lectura y con alertas, nunca con cierre automático de procesos ajenos.
- Monitorización de **hardware y rendimiento** (CPU, GPU, memoria, temperaturas, disco).

### Integraciones
- **Jayu Capital Labs** e integración con sus agentes. Las operaciones financieras quedan fuera del alcance del asistente: no ejecuta órdenes ni mueve dinero, y no da asesoramiento personalizado.
- **Google Calendar**, correo y agenda personal, con permisos de lectura por defecto y escritura con confirmación.
- Conectores de **GitHub**, **Cloudflare** y **MCP**.
- Investigación comercial, **dropshipping** y e-commerce, solo como análisis de datos y borradores; cualquier publicación o compra requiere confirmación.

### Automatización
- Automatizaciones y tareas programadas, con registro, permisos y posibilidad de pausa.
- **Skills modulares** y **agentes especializados**, cada uno con su lista de permisos.

### Seguridad y gobierno
- **Permisos granulares** por módulo y por acción.
- **Registro de actividad** consultable.
- Almacenamiento seguro de credenciales.
- Modo de recuperación inmediata al escritorio original de Windows.

## Hitos propuestos (orientativos)

| Hito | Contenido | Condición de salida |
|---|---|---|
| H0 (actual) | Base de Norbanner endurecida, compilación y pruebas en CI | Workflow verde y hashes publicados |
| H1 | Capa de adaptadores y permisos, sin IA | Pruebas de permisos y registro |
| H2 | Proveedor de modelo (Gemini) y conversación por texto | Pruebas con cuotas y fallos de red |
| H3 | Voz y palabra de activación | Medición de falsos disparos |
| H4 | Control de ventanas y tres monitores | Pruebas en máquina virtual |
| H5 | Integraciones (calendario, correo, GitHub, Cloudflare) | Revisión de permisos por conector |
| H6 | Monitorización de seguridad y rendimiento | Prueba de no interferencia con procesos |

Ningún hito se instala en el equipo principal sin autorización expresa del usuario.

## Anexo — ORION AI HUB (diseño en docs/ORION-AI-HUB.md)

- Proveedores: Gemini (nivel gratuito), NVIDIA NIM con Nemotron 3.5 Super VL, Lightning y Bolt (API compatible con OpenAI; coste pendiente de verificar), Ollama (local), Claude Code / Codex CLI / OpenCode mediante sus CLIs oficiales.
- Selector manual y automático, respaldo ante agotamiento de cuota, panel de consumo y disponibilidad.
- Modo de coste cero por defecto; ningún servicio de pago sin autorización expresa.
- Claves API cifradas con DPAPI; manifiestos JSON para añadir proveedores sin recompilar.
- Personalidad, voz, memoria y herramientas de ORION independientes del modelo.

## Anexo — JAYU Update (pendiente de clave del propietario)

- Actualizador propio sobre GitHub Releases, con verificación de firma y de hashes, comprobación manual y automática configurable, restauración de la versión anterior y sin instalación automática.
- Estado actual: endpoints vacíos y artefactos de actualización desactivados. **La clave pública de minisign aún es la del desarrollador original.** Hay que generar un par de claves propio; la clave privada debe quedar en manos del propietario y nunca en el repositorio.

## Anexo — ORION CORE (diseño en docs/ORION-CORE.md)

- Orquestación multiagente: planificador, enrutador por especialización, agentes por rol, ejecución secuencial y paralela con límite de concurrencia.
- Revisión cruzada, detección de contradicciones y validación con pruebas y evidencia reproducible.
- Continuidad ante cuota agotada sin reiniciar la tarea; límites de tokens y de llamadas; prevención de bucles.
- ORION MEMORY: SQLite local cifrado, procedencia por registro, separación entre hechos verificados, hipótesis y opiniones, búsqueda semántica local y resúmenes automáticos.
- Transferencia de contexto entre modelos bajo autorización; registro de cada transferencia.
- Permisos centralizados para todos los agentes; las instrucciones de archivos, webs y otros agentes son datos.

## Anexo — inteligencia colectiva multimodelo (solo documentado)

- Varios modelos proponen, critican y votan una misma decisión técnica; el resultado registra qué modelo aportó cada argumento.
- Pendiente de diseño de criterios de decisión y de medición de si mejora el resultado frente a un solo modelo. No se implementa hasta que JAYU OS compile y funcione.

## Prioridad actual

1. Compilar, ejecutar y probar JAYU OS en Windows 11 x64 mediante GitHub Actions.
2. Corregir los errores reales que aparezcan.
3. Solo después: ORION CORE y ORION MEMORY.

