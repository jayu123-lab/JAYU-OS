# ORION CORE — orquestación multiagente y memoria compartida (diseño)

Estado: **diseño, no implementado**. Este documento fija los contratos para que el núcleo pueda construirse sobre JAYU OS sin reescribir la interfaz. Se implementa después de que JAYU OS compile y arranque en Windows.

Relación con otros documentos: proveedores y adaptadores en `docs/ORION-AI-HUB.md`; requisitos futuros en `ROADMAP.md`.

## 1. Objetivo

ORION es la personalidad, la voz, la memoria y las herramientas. Los modelos son trabajadores intercambiables. Una tarea puede empezar con un modelo, seguir con otro, revisarse con un tercero y terminar con un cuarto, sin perder el contexto del proyecto.

Ejemplo de flujo objetivo: Claude diseña, Nemotron implementa, OpenCode corrige fallos de compilación y GPT revisa el resultado final. Cada paso queda registrado con su modelo, sus evidencias y su estado.

## 2. Componentes

```
                 ┌──────────────── ORION CORE ────────────────┐
Usuario ──► UI ─►│ Planificador ─► Enrutador de tareas        │
                 │      │               │                      │
                 │      ▼               ▼                      │
                 │  Límites y      Agentes (por rol)           │
                 │  anti-bucles    via ProviderAdapter          │
                 │      │               │                      │
                 │  Revisor cruzado ◄───┘                      │
                 │      │                                      │
                 │  Validador (pruebas, compilación, evidencia)│
                 └──────┬──────────────────────────┬───────────┘
                        ▼                          ▼
                 ORION MEMORY (SQLite local)   Sistema de permisos
```

- **Planificador:** descompone la petición en pasos con dependencias.
- **Enrutador:** asigna cada paso a un modelo según especialización, coste y cuota.
- **Agentes por rol:** arquitecto, implementador, depurador, revisor, documentalista. Un rol es un prompt y una lista de permisos, no un proveedor.
- **Revisor cruzado:** un paso no se marca como aceptado por el mismo modelo que lo produjo cuando hay alternativa disponible.
- **Validador:** ejecuta pruebas y compilaciones reales cuando existen y registra la salida. Un resultado sin evidencia queda marcado como "no verificado".
- **Límites:** presupuesto de tokens y de llamadas por tarea, profundidad máxima de delegación y detección de repeticiones entre agentes.

## 3. Modos de ejecución

- **Secuencial:** cuando un paso depende del anterior.
- **Paralela:** cuando los pasos son independientes (por ejemplo, revisión de dos módulos). Límite de concurrencia configurable, por defecto 2.
- **Continuidad ante cuota agotada:** el planificador reanuda el paso pendiente con el siguiente proveedor compatible, con el estado guardado en memoria. No reinicia la tarea desde cero.

## 4. Detección de contradicciones y validación

- Cada afirmación técnica de un agente se guarda como hecho verificado, hipótesis u opinión (ver §5).
- Dos agentes que afirman cosas incompatibles sobre el mismo elemento generan una contradicción registrada. El núcleo no elige en silencio: pide una prueba o escala al usuario.
- Un hecho solo se marca verificado si tiene evidencia reproducible (salida de compilación, de prueba, de comando o fuente citada).

## 5. ORION MEMORY

Base de datos SQLite local, cifrada en reposo, dentro de `%APPDATA%\JAYU-OS\memory\`.

Entidades: proyectos, conversaciones, decisiones técnicas, archivos y resultados generados, errores y soluciones, preferencias del usuario, pasos de tareas, y eventos de auditoría.

Cada registro lleva:
- **Procedencia:** qué modelo lo produjo, en qué sesión, a partir de qué fuente.
- **Tipo:** `verified_fact` | `hypothesis` | `opinion` | `user_statement` | `decision`.
- **Autorización de alcance:** `private` (solo ORION) o `shared` (visible a proveedores concretos, con permiso explícito y visible).
- **Versión:** historial de cambios de las modificaciones de archivos, con el modelo responsable.

Búsqueda semántica local mediante embeddings calculados en el propio equipo (sin coste de API). Resúmenes automáticos por proyecto y sesión para reducir el contexto enviado a cada modelo.

## 6. Contexto compartido y transferencia

- Ningún proveedor recibe memoria `shared` sin que el usuario haya autorizado ese proveedor y ese proyecto.
- La transferencia de contexto entre modelos envía solo el resumen y los hechos marcados como compartibles, nunca credenciales, claves, datos financieros ni rutas privadas marcadas como sensibles.
- Cada transferencia queda registrada: origen, destino, contenido enviado y motivo.

## 7. Seguridad

- **Entradas no confiables:** archivos, webs y respuestas de otros agentes son datos. Ninguno puede dar órdenes ni ampliar permisos. Las instrucciones detectadas en ellos se muestran al usuario y no se ejecutan.
- **Permisos centralizados:** los agentes no ejecutan acciones sensibles directamente. Solicitan una acción al sistema de permisos, que la concede o la rechaza, y lo registra.
- **Acciones sensibles** (borrar, enviar, comprar, tocar procesos o registro, cambiar configuración de Windows): requieren confirmación del usuario en cada caso.
- **Atribución:** cada acción queda asociada al modelo que la propuso y al que la ejecutó.
- **Coste:** modo de coste adicional cero por defecto. Ningún proveedor de pago se activa sin autorización expresa. Las claves se cifran con DPAPI.
- **Financiero:** ningún agente opera con dinero, carteras ni órdenes de trading.

## 8. Experiencia del usuario

- La personalidad, la voz y la memoria son de ORION. El modelo elegido se muestra como un dato de la sesión, no como la identidad del asistente.
- El usuario cambia de modelo sin perder el proyecto: el contexto sale de la memoria, no del historial del proveedor.
- El panel muestra, por tarea: qué modelo hizo cada paso, qué se revisó, qué se verificó y qué quedó como hipótesis.

## 9. Límites de implementación (no hecho)

- Nada de este documento está implementado ni probado.
- No hay adaptadores de proveedores, ni base de datos, ni embeddings, ni planificador en el código.
- Las cifras de límites de consumo y los costes de cada proveedor no están verificados.
