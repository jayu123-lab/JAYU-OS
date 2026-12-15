<div align="center">

<img src="assets/brand/jayu-os-256.png" alt="Logo de JAYU OS" width="128">

### Norbanner — una shell de escritorio estilo Caelestia para Windows

  Un marco alrededor de la pantalla, una barra vertical y paneles que salen de
  sus bordes, coloreados con Material You a partir de tu fondo de pantalla.

  [English](README.md) · [Español](README.es.md) · [Français](README.fr.md)

</div>

![Norbanner en Windows: la barra a la izquierda y, en su propio escritorio, un reloj, la letra en vivo y un widget de música](assets/screenshots/norbanner-desktop.jpg)

Norbanner lleva el aspecto y el comportamiento de
[Caelestia](https://github.com/caelestia-dots/shell), la shell de Quickshell
para Hyprland, a Windows 10 y 11. Está escrita en Rust sobre
Direct3D, Direct2D y DirectComposition; comparte el diseño de Caelestia, no su
código.

## Funciones

- **Una sola superficie continua.** Un marco fino rodea cada monitor, con la
  barra a la izquierda. Los paneles forman parte de la misma forma: se funden
  hacia fuera del marco con el movimiento expresivo de Material 3 en lugar de
  aparecer como ventanas. Las ventanas maximizadas quedan dentro del marco.
- **Barra.** Logo (abre el lanzador), escritorios virtuales como espacios de
  trabajo con indicador animado y las apps de cada uno, la ventana activa, los
  iconos ocultos de la bandeja, un reloj vertical, estado de red, Bluetooth,
  batería y Bloq Mayús, y botón de apagado. La batería abre un panel con carga,
  estado de carga y ahorro de energía. Desplaza la rueda sobre la barra para
  cambiar de escritorio, el volumen (mitad superior) o el brillo (mitad inferior).
- **Panel** (pasa el puntero por el borde superior): tu usuario y tiempo
  encendido, un reloj grande, el mes, medidores de CPU, memoria y disco y lo
  que suena, con controles y un arco de progreso alrededor de la carátula.
  La pestaña **Tiempo** muestra condiciones animadas, temperatura, sensación
  térmica, humedad, viento, lluvia, amanecer, atardecer, próximas horas y
  pronóstico de siete días.
- **Lanzador** (toca la tecla Windows o haz clic en el logo): búsqueda difusa
  entre las apps del menú Inicio con sus iconos; escribe `>` para comandos —
  calculadora, selector de fondos, variante del esquema de color,
  claro/oscuro, bloquear, cerrar sesión, suspender, reiniciar, apagar. Las
  cuentas muestran su resultado mientras escribes.
- **Apps fijadas.** Clic derecho en una app de la barra para fijarla; las
  fijadas y las abiertas comparten una tira.
- **Burbuja de apps en segundo plano.** Los iconos ocultos de la bandeja en
  una burbuja pequeña, solo iconos, con menú de clic derecho para abrir la
  app, mostrarla en su carpeta o cerrarla.
- **Menú de sesión** (botón de apagado): cerrar sesión, apagar, suspender y
  reiniciar, navegable con el teclado.
- **Deslizadores de volumen y brillo** en el borde derecho cuando cambia el
  nivel o al pasar el puntero. El brillo funciona en monitores externos por
  DDC/CI.
- **Material You.** Toda la shell toma sus colores del fondo de pantalla (o
  del color de énfasis de Windows, o uno que elijas), en nueve variantes,
  oscura o clara, y se recolorea al cambiar el fondo.
- **App de Configuración** al estilo de Nexus de Caelestia, en ocho idiomas,
  con vista previa en vivo de los colores. Los cambios se aplican al momento;
  `shell.json` también se puede editar a mano.
- **Programable:** `norbanner shell drawers toggle launcher`, `norbanner shell
  scheme variant vibrant`, `norbanner shell wallpaper set <archivo>`… (ver
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#ipc)).
- Un proceso guardián devuelve la barra de tareas y el área de trabajo si la
  shell se cierra de forma inesperada.

En [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) está cómo funciona y qué
módulos de Caelestia están hechos y cuáles vienen después.

## Su propio escritorio

Norbanner puede reemplazar el escritorio de Windows por el suyo, dibujado en
la GPU justo delante del fondo de pantalla. Actívalo en Configuración →
Paneles → *Escritorio*.

- **Tus iconos, sincronizados.** Los archivos y accesos directos de la
  carpeta Escritorio con sus iconos reales, partiendo de la disposición que
  ya tenía Windows. Selecciona varios arrastrando o con Ctrl y muévelos
  juntos; las casillas bajo el puntero se iluminan al arrastrar.
- **Menús modernos.** Un menú de clic derecho dibujado por Norbanner que
  conserva los comandos de Windows (Abrir con, Enviar a, Git, Propiedades…),
  para uno o varios elementos.
- **Categorías.** Cajas opcionales que ordenan los iconos por tipo (apps,
  carpetas, documentos, imágenes…) y se mueven y redimensionan como widgets;
  o disposición libre y orden por nombre o tipo.
- **Widgets.** Reloj (digital, analógico, apilado), música (cristal, onda,
  vinilo, póster, píldora, con aleatorio, repetir y los colores de la
  carátula), letra, calendario, notas, medidores del sistema y tu uso de
  Claude Code (leído en local desde `~/.claude`, no se envía nada).
- **Letras Beautiful.** Letras sincronizadas que se deslizan como en Apple
  Music: cada palabra se llena de luz al cantarla, las líneas de alrededor se
  desenfocan y tres puntos respiran en las pausas. También en la isla, y seis
  estilos más (karaoke, pop, onda, neón, máquina de escribir, líneas).
- **Un editor.** Pulsa *Editar escritorio* y cada widget tiene un inspector:
  estilo, color (los del tema o los tuyos), fondo (vidrio, vidrio líquido,
  sólido o ninguno), inclinación 3D en vivo, fuente (también las que
  instales), partes visibles, tamaño original y quitarlo.
- **Legible siempre.** Los widgets sobre el fondo de pantalla eligen texto
  claro u oscuro según lo que tienen detrás.
- **Temas del escritorio.** Siete temas en Configuración (Mínimo, Neón,
  Revista, Zen, Retro, Cyber, Estudio) que colocan y estilizan los widgets en
  un clic. Las carpetas pueden tomar los colores del tema.

## Capturas

<table>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/launcher.jpg" alt="Lanzador: apps fijadas y categorías"><br><sub>Lanzador: apps fijadas y categorías</sub></td>
<td width="50%" valign="top"><img src="assets/screenshots/dashboard.jpg" alt="Panel: reloj, calendario, recursos y la canción"><br><sub>Panel: reloj, calendario, recursos y la canción</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/desktop-editor.jpg" alt="Editor del escritorio con el inspector del widget"><br><sub>Editor del escritorio con el inspector del widget</sub></td>
<td width="50%" valign="top"><img src="assets/screenshots/desktop-menu.jpg" alt="Menú del escritorio con los comandos de Windows"><br><sub>Menú del escritorio con los comandos de Windows</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/settings-style.png" alt="Configuración: fondo y colores"><br><sub>Configuración: fondo y colores</sub></td>
<td width="50%" valign="top"><img src="assets/screenshots/settings-desktop.png" alt="Configuración: el escritorio"><br><sub>Configuración: el escritorio</sub></td>
</tr>
</table>

## Instalar

**[Descargar JAYU-OS-Setup.exe](https://github.com/OWNER/JAYU-OS/releases/latest/download/JAYU-OS-Setup.exe)**
(Windows 10 versión 1903 o posterior, o Windows 11; 64 bits). Se instala solo
para tu usuario, sin permisos de administrador. SmartScreen puede no
reconocerlo aún: elige **Más información → Ejecutar de todas formas**.

## Compilar y ejecutar

Requisitos: Rust con la toolchain MSVC y las Build Tools de C++ de Visual
Studio, Node.js y pnpm.

```powershell
cargo run -p norbanner                 # la shell
cargo run -p norbanner -- --restore    # devolver a mano la barra de tareas y el área de trabajo
```

Para probarla sin ocultar tu barra de tareas, usa una configuración de prueba:

```powershell
'{ "general": { "replaceTaskbar": false, "reserveSpace": false } }' > $env:TEMP\shell.json
$env:NORBANNER_CONFIG = "$env:TEMP\shell.json"; cargo run -p norbanner
```

Configuración:

```powershell
cd apps\settings
pnpm install
pnpm tauri dev
```

## Privacidad

Norbanner no recoge datos ni tiene telemetría. Hace dos peticiones de red,
ambas opcionales:

- Configuración consulta GitHub Releases por una versión nueva al abrirse (se
  desactiva en Configuración → General → *Buscar actualizaciones*).
- Las letras sincronizadas llegan de [LRCLIB](https://lrclib.net) (su API
  pública y gratuita), y solo si autorizas las búsquedas en línea
  (`dashboard.lyrics_online_consent`, desactivado por defecto). Una vez
  autorizado, el título, el artista, el álbum y la duración de la canción se
  envían a lrclib.net, solo mientras la isla de letras está activa. Hasta
  entonces no sale nada del equipo y la isla queda vacía. Las búsquedas se
  guardan en caché en el equipo durante la sesión. Los archivos `.lrc` locales
  nunca salen del equipo.

## Créditos

Norbanner se construyó a partir de dos proyectos de código abierto:

- **[Muelle](https://github.com/crafter-station/Muelle)** de Crafter Station
  y colaboradores (MIT): la base de código para Windows de la que partió
  Norbanner.
- **[Caelestia](https://github.com/caelestia-dots/shell)** de soramane y
  colaboradores: el diseño que sigue Norbanner.

Fuentes: [Rubik](https://fonts.google.com/specimen/Rubik)
(OFL), [Material Symbols](https://fonts.google.com/icons) (Apache 2.0) y
Faith Collapsing de nihilschiz (gratuita, no se vende; sus condiciones están
en `assets/fonts/FaithCollapsing-READ-ME.txt`).
Ciencia del color: [material-colors](https://crates.io/crates/material-colors).

## Licencia

[MIT](LICENSE)
