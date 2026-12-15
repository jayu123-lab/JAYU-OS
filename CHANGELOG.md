# Changelog / Cambios

Each release lists its changes in English and in Spanish. The release workflow
copies the section of the version being published into the GitHub release.

Cada versión lista sus cambios en inglés y en español. El flujo de publicación
copia la sección de la versión que se publica a la release de GitHub.

## [0.1.87]

### English

- **Swap the app icons and the app's name on the bar**: right-click an empty spot of the bar and choose "Swap app icons and name", or use the new button in Settings → Bar. The icons move to where the name was and the name to where the icons were. It works with the bar on any edge (left, right, top or bottom), and choosing it again puts them back.
- **Releases no longer fail when the build machine's antivirus is still starting**: the release check now waits for Microsoft Defender to come on before analyzing the files. The analysis is still required.

### Español

- **Intercambia los iconos y el nombre de la app en la barra**: clic derecho en un espacio vacío de la barra y elige "Intercambiar iconos y nombre de la app", o usa el botón nuevo en Configuración → Barra. Los iconos pasan a donde estaba el nombre y el nombre a donde estaban los iconos. Funciona con la barra en cualquier borde (izquierda, derecha, arriba o abajo), y elegirlo otra vez los devuelve a su sitio.
- **Las publicaciones ya no fallan cuando el antivirus de la máquina de compilación aún está arrancando**: la revisión espera a que Microsoft Defender se encienda antes de analizar los archivos. El análisis sigue siendo obligatorio.

## [0.1.85]

### English

- **Pin any shortcut to the bar**: right-click an empty spot of the bar and choose "Pin a shortcut…" to pick a program, shortcut or game launcher (`.exe`, `.lnk`, `.url`, `.bat`, `.cmd`). Desktop icons of those kinds also offer "Pin to bar". Pinned apps can still be dragged to reorder them.
- **Back to Windows**: a new button in the launcher's footer (next to power), and the `>windows` command, close Norbanner after asking, give the Windows taskbar back and restart Explorer.
- **Previous and next in the bar's music item**: besides play/pause, the bar now has previous and next buttons. They dim when the player cannot skip.
- **Narrower window list on top and bottom bars**: the window panel no longer stretches so wide when the bar is horizontal.
- **The desktop editor respects the bar**: its toolbar and the widget inspector now stay inside the free area, so they no longer press against a top or bottom bar.
- **A clearer commands list in the launcher**: commands are grouped (appearance, desktop, tools, session), with a thin line between groups. Each one shows what to type (`>neon`, `>dark`…), its icon sits on a tinted tile, and the ones that end the session are red. The neon frame has its own icon.
- **Settings looks cleaner**: the update notice is a compact strip instead of a large block, the side pane is narrower in small windows, cards have a soft border and hover, group titles are easier to tell apart, content keeps a readable width in large windows, and the update progress bar is drawn.
- Fixed: closing the launcher with the `>wallpaper` command still typed and opening it again showed the pinned apps as empty wallpaper slides. It now opens clean on its home view.

### Español

- **Ancla cualquier acceso directo a la barra**: clic derecho en un espacio vacío de la barra y elige "Anclar un acceso directo…" para escoger un programa, acceso directo o el launcher de un juego (`.exe`, `.lnk`, `.url`, `.bat`, `.cmd`). Los iconos del escritorio de esos tipos también ofrecen "Fijar en la barra". Las apps ancladas se siguen pudiendo arrastrar para reordenarlas.
- **Volver a Windows**: un botón nuevo en el pie del lanzador (junto a apagar), y el comando `>windows`, cierran Norbanner después de preguntar, devuelven la barra de tareas de Windows y reinician el Explorador.
- **Anterior y siguiente en la música de la barra**: además de reproducir/pausar, la barra tiene botones de anterior y siguiente. Se atenúan cuando el reproductor no puede saltar.
- **Lista de ventanas más angosta con la barra arriba o abajo**: el panel de ventanas ya no se estira tanto cuando la barra es horizontal.
- **El editor del escritorio respeta la barra**: su barra de herramientas y el inspector de widgets quedan dentro del área libre, así que ya no se pegan a una barra arriba o abajo.
- **Lista de comandos más clara en el lanzador**: los comandos van agrupados (apariencia, escritorio, herramientas, sesión), con una línea fina entre grupos. Cada uno muestra lo que hay que escribir (`>neon`, `>dark`…), su icono va en un cuadro con color y los que cierran la sesión van en rojo. El marco neón tiene su propio icono.
- **Ajustes se ve más limpio**: el aviso de actualización es una franja compacta en lugar de un bloque grande, el panel lateral es más angosto en ventanas pequeñas, las tarjetas tienen un borde suave y resaltado al pasar el ratón, los títulos de grupo se distinguen mejor, el contenido mantiene un ancho legible en ventanas grandes y la barra de progreso de la actualización se dibuja.
- Arreglado: al cerrar el lanzador con el comando `>wallpaper` escrito y volver a abrirlo, las apps ancladas salían como diapositivas de fondo vacías. Ahora abre limpio en su vista de inicio.

## [0.1.84]

### English

- **Wallpaper gallery in the launcher**: the `>wallpaper` command now shows a gallery of previews, with keyboard navigation, cached decoding and animated selection. Gallery style and animation can be configured in Settings.
- **More reliable weather location**: automatic location lookup now falls back to ipinfo.io when ipapi.co cannot provide a location, and repeated lookup errors are logged only once.
- **Safer Settings launch**: debug builds now open the development Settings app only when that exact executable is already running.
- **Weather stays visible in tight bars**: the weather item remains visible while optional bar content is reduced.
- **A categorized dashboard**: the top dashboard now opens on Dashboard and separates Media, Performance, Weather and Workspaces into their own pages. Category changes glide with a smooth fade-and-slide transition.
- **Settings opens once**: the launcher now starts the Settings app directly, without falling back to the configuration file in debug builds or launching it twice.
- Fixed: desktop widgets froze after leaving the desktop editor, or did not show at all, and with two monitors they did not work on the main one. A full-screen overlay window that hides nothing (a graphics card's overlay, Xbox Game Bar, a recorder) counted as an app covering the desktop, so the widgets stopped updating. Overlays are now ignored. When something really covers the desktop, the log now says which window it is.

### Español

- **Galería de fondos en el lanzador**: el comando `>wallpaper` ahora muestra una galería de vistas previas, con navegación por teclado, decodificación en caché y selección animada. El estilo y la animación de la galería se pueden configurar en Ajustes.
- **Ubicación del tiempo más fiable**: la ubicación automática ahora usa ipinfo.io cuando ipapi.co no puede proporcionar una ubicación, y los errores repetidos se registran una sola vez.
- **Apertura más segura de Ajustes**: las compilaciones de depuración ahora abren la aplicación de Ajustes de desarrollo solo cuando ese ejecutable exacto ya está en ejecución.
- **El tiempo sigue visible en barras estrechas**: el elemento del tiempo permanece visible mientras se reduce el contenido opcional de la barra.
- **Panel por categorías**: el panel superior ahora abre Panel y separa Multimedia, Rendimiento, Tiempo y Espacios en páginas propias. Los cambios de categoría usan una transición suave con desvanecimiento y desplazamiento.
- **Ajustes se abre una sola vez**: el lanzador inicia la aplicación Ajustes directamente, sin abrir el archivo de configuración en compilaciones de depuración ni lanzarla dos veces.
- Arreglado: los widgets del escritorio se congelaban al salir del editor del escritorio, o no aparecían, y con dos monitores no funcionaban en el principal. Una ventana superpuesta de pantalla completa que no tapa nada (el overlay de la tarjeta gráfica, la Xbox Game Bar, un grabador) contaba como una app que cubre el escritorio, así que los widgets dejaban de actualizarse. Ahora esas capas se ignoran. Cuando algo cubre de verdad el escritorio, el log dice qué ventana es.

## [0.1.82]

### English

- **Reorder pinned apps in the bar**: drag a pinned app along the bar to move it. As it passes another pinned app they swap places, and the new order is saved when you let go. A short press still opens or brings up the app as before. This works with the bar on any edge.

### Español

- **Reordenar las apps ancladas en la barra**: arrastra una app anclada a lo largo de la barra para moverla. Al pasar por encima de otra app anclada se intercambian de sitio, y el nuevo orden se guarda al soltar. Una pulsación corta sigue abriendo o trayendo al frente la app como antes. Funciona con la barra en cualquier borde.

## [0.1.81]

### English

- Fixed: maximized windows sometimes slipped under the bar for a few seconds and then moved back. Explorer recomputes the work area by itself now and then (for example when the hour changes) and made it the whole screen again. Norbanner noticed only every five seconds. It now registers the bar and frame with Explorer again, as invisible AppBars on each edge, so those recomputations keep the reserved space and windows no longer move. The work area is still also set directly, and it is checked every second instead of every five.
- Fixed: the hidden tray icons bubble could open over the Wi-Fi panel and stay there while the pointer moved over the network list. While the Wi-Fi, Bluetooth or battery panel or the launcher is open, the bubble no longer opens on hover. Clicking the tray button closes the panel first.

### Español

- Arreglado: a veces las ventanas maximizadas se metían unos segundos debajo de la barra y luego volvían a su sitio. Explorer recalcula por su cuenta el área de trabajo de vez en cuando (por ejemplo, al cambiar la hora) y la volvía a poner como la pantalla entera. Norbanner solo lo notaba cada cinco segundos. Ahora vuelve a registrar la barra y el marco en Explorer, como AppBars invisibles en cada borde, así que esos recálculos respetan el espacio reservado y las ventanas ya no se mueven. El área de trabajo se sigue fijando también directamente y se revisa cada segundo en vez de cada cinco.
- Arreglado: la burbuja de iconos ocultos de la bandeja podía abrirse encima del panel de Wi-Fi y quedarse ahí mientras el puntero pasaba por la lista de redes. Con el panel de Wi-Fi, Bluetooth o batería, o el lanzador abiertos, la burbuja ya no se abre al pasar el ratón. Al hacer clic en el botón de la bandeja, primero se cierra el panel.

## [0.1.80]

### English

- Fixed: desktop widgets could sit under the bar or the frame (for example the lyrics widget against the left edge, cut off by a left bar). Widgets now always stay in the part of the screen the bar and frame leave free, with the bar on any edge: left, right, top or bottom. They are kept there when drawn, dragged, resized, added or moved to a free place. Their saved positions are not changed, so moving the bar to another edge and back puts them where they were.
- Desktop icons and category boxes also stay clear of the bar and frame, even at a moment when Windows drops the reserved space.

### Español

- Arreglado: los widgets del escritorio podían quedar debajo de la barra o del marco (por ejemplo, el widget de letras pegado al borde izquierdo, cortado por la barra izquierda). Ahora los widgets siempre se quedan en la parte de la pantalla que dejan libre la barra y el marco, con la barra en cualquier borde: izquierda, derecha, arriba o abajo. Se mantienen ahí al dibujarlos, arrastrarlos, cambiarles el tamaño, añadirlos o moverlos a un hueco libre. Sus posiciones guardadas no cambian, así que si mueves la barra a otro borde y la devuelves, vuelven a donde estaban.
- Los iconos del escritorio y las cajas de categorías tampoco se meten bajo la barra ni el marco, aunque Windows suelte un momento el espacio reservado.

## [0.1.79]

### English

- **A cleaner Star Play**: the start screen is now pure black, like an arcade cabinet. Only the stars racing at you, the **STAR PLAY** title, the PLAY button and the countdown remain. The striped sun, the coloured sky, the grid floor, the scan lines and the Norbanner logo are gone.

### Español

- **Un Star Play más limpio**: la pantalla de entrada ahora es negra por completo, como una máquina arcade. Solo quedan las estrellas que vienen hacia ti, el título **STAR PLAY**, el botón PLAY y la cuenta atrás. Se quitaron el sol a rayas, el cielo de colores, el suelo cuadriculado, las líneas de escaneo y el logo de Norbanner.

## [0.1.78]

### English

- **The battery follows the bar**: on a bar at the top or bottom, the battery capsule now lies down, with its terminal on the right, the liquid filling from left to right and the percentage beside it. On a bar at the left or right edge it stands up as before, with the percentage under it.

### Español

- **La batería sigue a la barra**: con la barra arriba o abajo, la cápsula de la batería ahora va acostada, con el borne a la derecha, el líquido llenándose de izquierda a derecha y el porcentaje al lado. Con la barra a la izquierda o a la derecha va de pie como antes, con el porcentaje debajo.

## [0.1.77]

### English

- Fixed: since 0.1.76, windows went under the bar and the frame, in any bar position. Announcing the new work area made Explorer (with its taskbar hidden) recompute it at once as the whole screen. Norbanner then spent its time putting it back. The reservation is now set without announcing it, so it stays.
- Fixed: windows that were already maximized now fit inside the frame as soon as the space is reserved, without having to maximize them again. When the space is given back, they grow back to the whole screen.

### Español

- Arreglado: desde la 0.1.76 las ventanas se metían debajo de la barra y del marco, con la barra en cualquier posición. Al anunciar la nueva área de trabajo, Explorer (con su barra de tareas oculta) la recalculaba al instante como la pantalla entera. Norbanner se pasaba el tiempo volviendo a ponerla. Ahora la reserva se aplica sin anunciarla y se mantiene.
- Arreglado: las ventanas que ya estaban maximizadas se ajustan dentro del marco en cuanto se reserva el espacio, sin tener que volver a maximizarlas. Al liberar el espacio vuelven a ocupar toda la pantalla.

## [0.1.76]

### English

- **Reserving the bar's space without AppBars**: the room the bar and frame take is now worked out per monitor (from `GetMonitorInfoW`) and set directly as that monitor's work area (`SPI_SETWORKAREA`), instead of registering AppBar windows with `SHAppBarMessage`. It is redone when the screens change (`WM_DISPLAYCHANGE`). If Windows resets it, it goes back within a second. If another program keeps fighting over it, Norbanner leaves it alone for a minute instead of looping. The original work area of each monitor is restored when the space is released or the shell closes.
- The bar's items are now laid out by a small flex container that runs vertically or horizontally. Fixed items keep their length, spacers share what is left, and centred mode gathers them in the middle. The side bars and the top and bottom bars share a single layout instead of duplicated arithmetic.

### Español

- **Reserva del espacio de la barra sin AppBars**: el espacio que ocupan la barra y el marco ahora se calcula por monitor (con `GetMonitorInfoW`) y se aplica directamente como el área de trabajo de ese monitor (`SPI_SETWORKAREA`), en lugar de registrar ventanas AppBar con `SHAppBarMessage`. Se vuelve a calcular cuando cambian las pantallas (`WM_DISPLAYCHANGE`). Si Windows la restablece, se vuelve a poner en menos de un segundo. Si otro programa se la pelea en bucle, Norbanner le cede un minuto en vez de entrar en un bucle. Al liberar el espacio o cerrar el shell se restaura el área de trabajo original de cada monitor.
- Los elementos de la barra ahora los coloca un pequeño contenedor flex que funciona en vertical o en horizontal. Los elementos fijos conservan su tamaño, los espaciadores se reparten el resto y el modo centrado los junta en el medio. Las barras laterales y las barras de arriba y abajo comparten un único layout en vez de cálculos duplicados.

## [0.1.75]

### English

- Fixed: the **Neon frame** switch in the desktop's right-click menu (and the `>neon` command) did nothing. The change was never saved, so the next read of the settings undid it at once. It now turns the neon frame on and off and is remembered.

### Español

- Arreglado: el interruptor **Marco neón** del menú del clic derecho del escritorio (y el comando `>neon`) no hacía nada. El cambio no se guardaba, así que la siguiente lectura de los ajustes lo deshacía al instante. Ahora enciende y apaga el marco neón y se recuerda.

## [0.1.74]

### English

- **The neon frame follows the bubbles**: it now runs along the whole edge of the shell's surface, around every bubble that grows out of the frame (the hidden icons, the volume, Wi-Fi…) instead of cutting across them, and its glow falls off softly into the windows' area. The surface's own shader draws it, so it costs almost nothing.

### Español

- **El marco neón sigue las burbujas**: ahora recorre todo el borde de la superficie del shell, rodeando cada burbuja que sale del marco (iconos ocultos, volumen, Wi-Fi…) en vez de cruzarlas, y su resplandor se difumina suavemente hacia el área de ventanas. Lo dibuja el propio shader de la superficie, así que apenas cuesta rendimiento.

## [0.1.73]

### English

- **Smoother desktop editing.** Three things made the editor stutter, and all are fixed:
  - Its grid was thousands of dots drawn one by one on every frame. It is now drawn once into a picture, at the screen's real pixels.
  - Each tilted widget made a new offscreen picture on the GPU on every frame. Those pictures are now kept and reused.
  - Every frame of anything (the bar's too) laid out the desktop's icons and drop places for every screen. Now only the screens being redrawn are laid out.
- **Neon frame on or off at hand**: besides Settings → Appearance → Neon frame, the desktop's right-click menu has a "Neon frame" switch, and the launcher has the command `>neon`.

### Español

- **Editar el escritorio va más fluido.** Tres cosas hacían ir a tirones el editor, y las tres están arregladas:
  - Su rejilla eran miles de puntos dibujados uno a uno en cada fotograma. Ahora se dibuja una sola vez en una imagen, con los píxeles reales de la pantalla.
  - Cada widget inclinado creaba una imagen nueva en la GPU en cada fotograma. Ahora esas imágenes se guardan y se reutilizan.
  - Cada fotograma de cualquier cosa (también de la barra) recolocaba los iconos y las zonas de soltar de todas las pantallas. Ahora solo se recolocan las pantallas que se redibujan.
- **Marco neón a mano**: además de Ajustes → Apariencia → Marco neón, el menú del clic derecho del escritorio tiene el interruptor «Marco neón», y el lanzador tiene el comando `>neon`.

## [0.1.72]

### English

- The bar's music item now shows only on a top or bottom bar; a side bar no longer shows the cover with its progress ring.

### Español

- El elemento de música de la barra ahora solo aparece en una barra superior o inferior; una barra lateral ya no muestra la portada con su anillo de progreso.

## [0.1.71]

### English

- **An idle shell now really sleeps.** Until now a 33 ms timer woke Norbanner 30 times a second, all the time, to look where the pointer was (and another one 25 times a second for the avatar's beat). The mouse is now followed through raw input: Windows says when it moves (no hook, so the mouse never slows down), and the quick timers run only while something needs them: right after the mouse moves, while something on screen moves on its own (the launcher, a spinner, the charger animation, the neon frame or the music while a song plays) and the avatar's beat only while it shows. With nothing going on, Norbanner waits in its message loop and wakes once a second for the clock.

### Español

- **El shell en reposo ahora duerme de verdad.** Hasta ahora un temporizador de 33 ms despertaba a Norbanner 30 veces por segundo, siempre, para mirar dónde estaba el puntero (y otro, 25 veces por segundo, para el latido del avatar). Ahora el ratón se sigue con raw input: Windows avisa cuando se mueve (sin hook, así que el ratón nunca se ralentiza), y los temporizadores rápidos solo funcionan mientras algo los necesita: justo después de mover el ratón, mientras algo en pantalla se mueve solo (el lanzador, un indicador de carga, la animación del cargador, el marco neón o la música mientras suena una canción) y el latido del avatar solo mientras se ve. Si no pasa nada, Norbanner espera en su bucle de mensajes y despierta una vez por segundo para el reloj.

## [0.1.70]

### English

- Fixed: **memory kept growing** (up to hundreds of MB) while using the desktop. Every new wallpaper and every song's cover stayed in video memory forever; the old ones are now let go, and the shell keeps at most 160 MB of pictures on the GPU, letting the oldest go first. The wallpaper slider's pictures go when it closes.
- Fixed: **freezes with Wallpaper Engine and the desktop's widgets.** Wallpaper Engine rewrites its settings file often, and each time Norbanner decoded the wallpaper again at full screen size (and kept it). Now only a real change of Wallpaper Engine's wallpaper counts, and the full-size picture isn't decoded at all while Wallpaper Engine shows its own (the desktop doesn't paint it).
- Wallpaper Engine's (and Lively's) window no longer counts as an app covering the desktop, so the widgets don't vanish because of it. If another program keeps moving the desktop's windows back and forth, Norbanner now gives way for a few seconds instead of fighting it in a loop (which could freeze the screen), and writes it in its log.

### Español

- Arreglado: **la memoria no paraba de crecer** (hasta cientos de MB) al usar el escritorio. Cada fondo nuevo y la portada de cada canción se quedaban para siempre en la memoria de vídeo; ahora los antiguos se liberan, y el shell guarda como máximo 160 MB de imágenes en la GPU, liberando primero las más antiguas. Las imágenes del carrusel de fondos se liberan al cerrarlo.
- Arreglado: **congelamientos con Wallpaper Engine y los widgets del escritorio.** Wallpaper Engine reescribe a menudo su archivo de ajustes, y cada vez Norbanner volvía a decodificar el fondo a tamaño de pantalla completa (y lo guardaba). Ahora solo cuenta un cambio real del fondo de Wallpaper Engine, y la imagen a tamaño completo ni siquiera se decodifica mientras Wallpaper Engine muestra el suyo (el escritorio no la pinta).
- La ventana de Wallpaper Engine (y la de Lively) ya no cuenta como una app que tapa el escritorio, así que los widgets no desaparecen por su culpa. Si otro programa mueve una y otra vez las ventanas del escritorio, Norbanner ahora le cede el sitio unos segundos en vez de pelearse con él en bucle (lo que podía congelar la pantalla) y lo anota en su registro.

## [0.1.69]

### English

- **Performance profiles**: Settings → Appearance → Performance offers **Maximum performance**, **Balanced** and **Visual**. Maximum performance really lightens the shell: the desktop's moving widgets run at 20 frames a second (instead of 30–60), animations are shorter, the lyrics island moves less often, panels are drawn without the frosted-glass blur and the neon frame is off. Visual runs every effect at the smoothest rate. The neon frame and the visualizers no longer redraw behind a full-screen app.
- **Wallpaper command, now a slider**: `>wallpaper ` in the launcher shows the folder's wallpapers as little desktops (the bar and the frame drawn over each, as they will look), the chosen one in the middle and its neighbours at the sides, gliding smoothly. ←/→, the wheel, the arrows, the dots or a click on a neighbour move through them; it starts on the wallpaper set now, marked "Current". Enter, a click on the middle one or **Apply** sets it without closing the launcher.
- **Commands show what they are doing**: "Applying wallpaper…" with a spinner, then "Wallpaper applied" (or what went wrong, for example when Wallpaper Engine controls the wallpaper); changing the theme's look says "Done". Commands that open something (the desktop editor, settings…) close the launcher first so it isn't in the way, and the screenshot button waits for the launcher to go so it isn't in the picture.
- **Music in the bar**: a new bar item shows the song playing (cover, a little equalizer, title and artist, play/pause and a thin progress line) on a top or bottom bar; on a side bar, the cover with its progress as a ring. It only appears while something plays, and Settings → Bar → Items moves it or turns it off.
- **Centered bar**: Settings → Bar → Centered gathers the bar's items in the middle on a soft glass island, like a dock.

### Español

- **Perfiles de rendimiento**: Ajustes → Apariencia → Rendimiento ofrece **Rendimiento máximo**, **Equilibrado** y **Visual**. Rendimiento máximo aligera de verdad el shell: los widgets animados del escritorio van a 20 fotogramas por segundo (en vez de 30–60), las animaciones son más cortas, la isla de letras se mueve con menos frecuencia, los paneles se dibujan sin el desenfoque de cristal y el marco neón se apaga. Visual ejecuta todos los efectos con la máxima fluidez. El marco neón y los visualizadores ya no se redibujan detrás de una app a pantalla completa.
- **El comando Wallpaper, ahora un carrusel**: `>wallpaper ` en el lanzador muestra los fondos de la carpeta como pequeños escritorios (con la barra y el marco dibujados encima, tal como se verán), el elegido en el centro y sus vecinos a los lados, deslizándose con suavidad. ←/→, la rueda, las flechas, los puntos o un clic en un vecino recorren la lista; empieza en el fondo actual, marcado «Actual». Enter, un clic en el del centro o **Aplicar** lo pone sin cerrar el lanzador.
- **Los comandos muestran lo que hacen**: «Aplicando fondo…» con un indicador giratorio, luego «Fondo aplicado» (o qué falló, por ejemplo cuando Wallpaper Engine controla el fondo); cambiar el aspecto del tema dice «Listo». Los comandos que abren algo (el editor de escritorio, los ajustes…) cierran antes el lanzador para que no estorbe, y el botón de captura espera a que el lanzador se vaya para que no salga en la imagen.
- **Música en la barra**: un nuevo elemento de la barra muestra la canción que suena (portada, un pequeño ecualizador, título y artista, reproducir/pausa y una fina línea de progreso) en una barra superior o inferior; en una barra lateral, la portada con su progreso como anillo. Solo aparece mientras suena algo, y Ajustes → Barra → Elementos permite moverlo o desactivarlo.
- **Barra centrada**: Ajustes → Barra → Centrada reúne los elementos de la barra en el centro sobre una isla de cristal suave, como un dock.

## [0.1.68]

### English

- **Star Play**, a new start screen in arcade style: pixel lettering, a sunset over a neon grid, a starfield and a big **PLAY** button. Press PLAY, Enter or Space to go in, or it goes in by itself after a five-second countdown that never starts over. Going in flashes and dissolves into the desktop. It shows over everything until then, and Settings → Appearance → Startup animation turns it off.
- **Game Over screens** in the same style before shutting down (GAME OVER), restarting (NEW GAME), signing out (PLAYER OUT) and sleeping (PAUSE).
- **Audio visualizer widget**: shows the sound playing on the PC, whatever app plays it, in six styles: bars, wave, circle, fluid, minimal and pulse (follows the beat). It takes the cover's colour unless you pick another colour, and breathes quietly in silence. The sound is only analysed while a song plays and something shows it.
- **Neon frame**: a soft light around the windows' area in the playing song's cover colour, brighter on each beat. Settings → Appearance → Neon frame turns it off.
- **Drip widget**: the liquid takes the colour of the song's cover, and the drips move more naturally: they stretch slowly, faster as they get heavier, let go, then spring back with a small wobble.

### Español

- **Star Play**, una nueva pantalla de inicio estilo arcade: letras pixeladas, un atardecer sobre una cuadrícula neón, un campo de estrellas y un gran botón **PLAY**. Pulsa PLAY, Enter o Espacio para entrar; si no, entra sola tras una cuenta regresiva de cinco segundos que nunca se reinicia. Al entrar hay un destello y se disuelve en el escritorio. Hasta entonces se muestra por encima de todo, y Ajustes → Apariencia → Animación de inicio la desactiva.
- **Pantallas de Game Over** con el mismo estilo antes de apagar (GAME OVER), reiniciar (NEW GAME), cerrar sesión (PLAYER OUT) y suspender (PAUSE).
- **Widget visualizador de audio**: muestra el sonido que suena en el PC, lo reproduzca la app que sea, en seis estilos: barras, onda, círculo, fluido, mínimo y pulso (sigue el ritmo). Toma el color de la portada salvo que elijas otro, y respira suavemente en silencio. El sonido solo se analiza mientras suena una canción y algo lo muestra.
- **Marco neón**: una luz suave alrededor del área de ventanas con el color de la portada de la canción, más intensa en cada golpe. Ajustes → Apariencia → Marco neón lo desactiva.
- **Widget de goteo**: el líquido toma el color de la portada de la canción y las gotas se mueven de forma más natural: se estiran despacio, más rápido a medida que pesan, se sueltan y vuelven con un pequeño rebote.

## [0.1.67]

### English

- **Wallpaper Engine has priority.** While it runs, Norbanner's desktop no longer paints its own wallpaper (or a still preview of Wallpaper Engine's) over it, so the moving wallpaper shows. Norbanner notices within a few seconds when Wallpaper Engine starts, closes or starts again, without a restart, and its own wallpaper comes back when Wallpaper Engine closes. The shell's colours follow whichever wallpaper shows.
- **Tilt both ways**: besides the horizontal tilt, widgets can tilt vertically (top or bottom closer), and both combine. The desktop editor and the widget menu offer both, shown live on the widget.
- **Reset theme colour**: the desktop editor has a button that puts a widget back in the theme's colour, and Settings → Appearance has one that brings back the theme's default colours (source and variant) without touching anything else.
- **Charger animation**: plugging the charger in or out makes the bar's battery glow for about three seconds (light running up the liquid and the bolt beating in, or the bolt shrinking away), and a small notice in the lower right corner says "Charging · 45 %", "Connected" or "Unplugged". It only happens on a real change.

### Español

- **Wallpaper Engine tiene prioridad.** Mientras se ejecuta, el escritorio de Norbanner ya no pinta su propio fondo (ni una vista previa fija del de Wallpaper Engine) encima, así que se ve el fondo animado. Norbanner nota en pocos segundos cuándo Wallpaper Engine se inicia, se cierra o vuelve a iniciarse, sin reiniciar, y su propio fondo vuelve cuando Wallpaper Engine se cierra. Los colores del shell siguen al fondo que se ve.
- **Inclinación en los dos ejes**: además de la inclinación horizontal, los widgets pueden inclinarse en vertical (arriba o abajo más cerca), y ambas se combinan. El editor de escritorio y el menú del widget ofrecen las dos, con vista previa en el propio widget.
- **Restablecer color del tema**: el editor de escritorio tiene un botón que devuelve un widget al color del tema, y Ajustes → Apariencia tiene otro que recupera los colores predeterminados del tema (origen y variante) sin tocar nada más.
- **Animación del cargador**: al conectar o desconectar el cargador, la batería de la barra se ilumina unos tres segundos (luz que sube por el líquido y el rayo que late, o el rayo que se encoge) y un pequeño aviso en la esquina inferior derecha dice «Cargando · 45 %», «Conectado» o «Desconectado». Solo ocurre con un cambio real.

## [0.1.66]

### English

- Fixed: **Enter or Space opened Windows' Start menu.** Windows' hidden taskbar could keep the keyboard focus with its Start button selected (after a click on the desktop, Win+D, or closing the window in front); those two keys no longer reach it. Every Windows shortcut keeps working.
- **Notes are kept apart from their widgets**, in `%APPDATA%\Norbanner\notes\notes.json`, and saved as you type: removing a notes widget no longer loses its note. Under each note, a strip of the other kept notes scrolls sideways (mouse wheel): click one to open and edit it there, × deletes it for good, and + starts a new note. The widget's menu has "Open notes folder".
- Fixed: dragging the music widget sometimes opened the player instead of moving it. A press on a widget now moves it as soon as the pointer moves; a click still opens the player and the controls still work.
- The **update bubble** has two choices: **Update now** downloads and installs in the background while the bubble shows the download, the installation and any error (with Try again); **Later** puts it off for a few hours without forgetting the update. After updating, the bubble says so.

### Español

- Arreglado: **Enter o Espacio abrían el menú Inicio de Windows.** La barra de tareas oculta de Windows podía quedarse con el foco del teclado y su botón Inicio seleccionado (tras un clic en el escritorio, Win+D o cerrar la ventana de delante); esas dos teclas ya no le llegan. Todos los atajos de Windows siguen funcionando.
- **Las notas se guardan aparte de sus widgets**, en `%APPDATA%\Norbanner\notes\notes.json`, y se guardan mientras escribes: quitar un widget de notas ya no pierde su nota. Bajo cada nota, una franja con las demás notas guardadas se desplaza de lado (rueda del ratón): un clic abre una para editarla ahí, × la borra para siempre y + empieza una nota nueva. El menú del widget tiene "Abrir carpeta de notas".
- Arreglado: al arrastrar el widget de música a veces se abría el reproductor en vez de moverse. Ahora, al pulsar sobre un widget, se mueve en cuanto el puntero se desplaza; un clic sigue abriendo el reproductor y los controles siguen funcionando.
- La **burbuja de actualización** tiene dos opciones: **Actualizar ahora** descarga e instala en segundo plano mientras la burbuja muestra la descarga, la instalación y cualquier error (con Reintentar); **Más tarde** la pospone unas horas sin olvidar la actualización. Tras actualizar, la burbuja lo indica.

## [0.1.65]

### English

- Fixed: **automatic updates stopped reaching installed copies.** Releases without Windows code signing no longer published the updater's `latest.json` and signature, so Norbanner never saw 0.1.64. They are published again whenever the updater signature exists, and this version reaches everyone.
- Also arriving with this update, from the work merged since 0.1.63:
  - The bar can sit on any screen edge (left, right, top or bottom), with the dashboard and launcher sides movable.
  - Windows' own context menu for apps in the launcher, Task Manager from the bar, and running as administrator.
  - Wallpaper Engine: Norbanner follows its wallpaper for the theme colours, picking them from its colourful pixels, never overwrites it, and no longer makes it pause as if a full-screen app were running.
  - Sleep works on Modern Standby PCs too.
  - Fixed the desktop edit toolbar staying on screen after pressing Done, and the window preview panel opening away from its tile on top and bottom bars.

### Español

- Arreglado: **las actualizaciones automáticas dejaron de llegar a los equipos.** Las versiones sin firma de código de Windows ya no publicaban el `latest.json` ni la firma del actualizador, así que Norbanner nunca vio la 0.1.64. Vuelven a publicarse siempre que existe la firma del actualizador, y esta versión llega a todos.
- Llega también con esta actualización, de lo fusionado desde la 0.1.63:
  - La barra puede ir en cualquier borde de la pantalla (izquierda, derecha, arriba o abajo), y se pueden mover los lados del panel y del lanzador.
  - El menú contextual propio de Windows para las apps del lanzador, el Administrador de tareas desde la barra y ejecutar como administrador.
  - Wallpaper Engine: Norbanner sigue su fondo para los colores del tema, tomándolos de sus píxeles con más color, nunca lo sobrescribe y ya no hace que se pause como si hubiera una app a pantalla completa.
  - La suspensión funciona también en equipos con Modern Standby.
  - Arreglado que la barra de edición del escritorio se quedara en pantalla tras pulsar Listo, y que el panel de vistas previas de ventanas se abriera lejos de su icono con la barra arriba o abajo.

## [0.1.64]

### English

- The **Dashboard has two tabs**, Dashboard and Weather. Weather is a full-size page with animated conditions, temperature, feels-like, today's high/low, humidity, wind, rain chance, sunrise/sunset, the next hours and a seven-day forecast.
- A new **Weather** bar item (Settings → Bar → Items, off by default) shows the animated icon and temperature on side, top or bottom bars. A click opens the Dashboard on Weather; enabled items refresh every 30 minutes.
- Weather uses IP-based location when no place is configured, refreshes stale data when opened, and offers Refresh/Try again actions.
- The **battery status** now opens a matching popout with charge, charging state, Energy Saver state and a Power Settings button. It closes on outside clicks and keeps the same glass/colour treatment as the rest of the shell.
- CPU, memory and disk meters have clearer labels, transparent tracks and gradient fills.
- Settings now reports malformed `shell.json` errors instead of silently replacing them with defaults, serializes saves to avoid races, and refreshes wallpaper previews after clearing the wallpaper.
- Fixed stale wallpaper worker results, fallback to the normal wallpaper when Wallpaper Engine's file cannot decode, and malformed drawer IPC commands.

### Español

- El **Panel tiene dos pestañas**, Panel y Tiempo. Tiempo ocupa una página completa con condiciones animadas, temperatura, sensación térmica, máximas/mínimas de hoy, humedad, viento, probabilidad de lluvia, amanecer/atardecer, próximas horas y pronóstico de siete días.
- Nuevo elemento **Tiempo** en la barra (Ajustes → Barra → Elementos, desactivado por defecto): icono animado y temperatura en barras laterales, superiores o inferiores. Un clic abre el Panel en Tiempo; los elementos activos se actualizan cada 30 minutos.
- Tiempo detecta la ubicación por IP cuando no se configura una ciudad, renueva datos antiguos al abrirse y ofrece acciones Actualizar/Reintentar.
- El **estado de batería** abre ahora un panel coherente con carga, estado de carga, ahorro de energía y botón de Configuración de energía. Se cierra al hacer clic fuera y usa el mismo cristal y colores del resto de la shell.
- Los medidores de CPU, memoria y disco tienen etiquetas más claras, pistas transparentes y rellenos degradados.
- Configuración informa ahora de errores de `shell.json` mal formado, guarda cambios en orden para evitar carreras y actualiza la vista previa del fondo al borrarlo.
- Corregidos resultados antiguos de workers de fondo, el fallback al fondo normal si el archivo de Wallpaper Engine no se puede decodificar y comandos IPC de paneles mal formados.

## [0.1.63]

### English

- New **Outline** clock style: hollow numbers drawn only by a white edge, with the date below outlined the same way.
- Every clock style now draws its date in its own look: in the time's gradient (digital, stacked, gradient), glowing (neon), on a dark glass strip (flip), made of dots (LED dots), and in the accent colour (rings, orbit).

### Español

- Nuevo estilo de reloj **Contorno**: números huecos, dibujados solo con un borde blanco, y la fecha de abajo con el mismo contorno.
- Cada estilo de reloj dibuja ahora la fecha a su manera: con el degradado de la hora (digital, apilado, degradado), brillando (neón), sobre una franja de cristal oscuro (flip), hecha de puntos (puntos LED) y en el color de acento (anillos, órbita).

## [0.1.62]

### English

- The flip clock's cards are dark, see-through glass with a touch of the
  theme's colour and light digits. While a card flips, the digit behind it
  no longer shows through the turning flap.

### Español

- Las tarjetas del reloj flip son de cristal oscuro translúcido, con un toque
  del color del tema y dígitos claros. Mientras una tarjeta se voltea, el
  dígito de detrás ya no se transparenta a través de la paleta que gira.

## [0.1.61]

### English

- Eight new styles for the clock widget (right-click it → Style):
  - Flip: one light card per digit, split across the middle, that flips
    over when the digit changes, as a split-flap clock.
  - Neon: glowing digits in the theme's colour.
  - Words: a grid of letters that lights up the time in words ("SON LAS
    DIEZ Y CUARTO", "IT IS A QUARTER PAST TEN"), with a dot for each minute
    between the fives.
  - Rings: hours, minutes and seconds as progress rings, the time beside.
  - LED dots: the time drawn in dots.
  - Orbit: the hour, minute and second as planets around a sun.
  - Big gradient: the time in very bold type with the theme's gradient.
  - Retro LCD: a lit LCD panel with its unlit segments showing faintly.

### Español

- Ocho estilos nuevos para el widget de reloj (clic derecho → Estilo):
  - Flip: una tarjeta clara por dígito, partida por la mitad, que se voltea
    cuando cambia el dígito, como un reloj de paletas.
  - Neón: dígitos que brillan con el color del tema.
  - Palabras: una cuadrícula de letras que enciende la hora en palabras
    ("SON LAS DIEZ Y CUARTO"), con un punto por cada minuto entre los cincos.
  - Anillos: horas, minutos y segundos como anillos de progreso, con la hora
    al lado.
  - Puntos LED: la hora dibujada con puntos.
  - Órbita: la hora, los minutos y los segundos como planetas alrededor de un
    sol.
  - Degradado grande: la hora en letra muy gruesa con el degradado del tema.
  - LCD retro: una pantalla LCD encendida con sus segmentos apagados
    visibles de fondo.

## [0.1.60]

### English

- Fixed: pausing Spotify (or another player) sometimes made its window
  panel lose the player and show the plain window list, because Windows can
  hand its "current" media session to another app (a paused browser tab) as
  soon as the player pauses. Norbanner now keeps following the player while
  it is open and paused, and moves to another app only when that one starts
  playing.

### Español

- Arreglado: al pausar Spotify (u otro reproductor) su panel de ventana a
  veces perdía el reproductor y mostraba la lista de ventanas, porque
  Windows puede pasar su sesión multimedia "actual" a otra app (una pestaña
  del navegador en pausa) en cuanto el reproductor se pausa. Ahora
  Norbanner sigue al reproductor mientras esté abierto y en pausa, y solo
  cambia a otra app cuando esa empieza a sonar.

## [0.1.59]

### English

- Fixed: with the Wi-Fi panel (or Bluetooth, the mixer or the launcher)
  open, the pointer over the user's picture opened the session bubble on top
  of it, the two drawn over each other. The pointer no longer opens it while
  another panel is open; a click on the picture closes those panels and
  opens it.

### Español

- Arreglado: con el panel de Wi-Fi (o el de Bluetooth, el mezclador o el
  lanzador) abierto, pasar el ratón por la foto del usuario abría la burbuja
  de sesión encima y se dibujaban una sobre otra. Ahora el ratón no la abre
  mientras otro panel está abierto; un clic en la foto cierra esos paneles y
  la abre.

## [0.1.58]

### English

- New "Drip" style for the music widget: a melting glass card whose drips
  swell and let go of drops while a song plays. The drops fall to the bottom
  of the screen, splash, and gather into a see-through liquid that spreads
  out and slowly fills the desktop, like a jar, with waves, ripples where
  drops land and rising bubbles. It stays (even after a restart) until you
  clean it up: the "Clean up" button on the liquid, or "Clean up the drips"
  in the widget's or the desktop's menu. Its rhythm (slow, normal, fast) is
  in the widget's menu.

### Español

- Nuevo estilo "Goteo" para el widget de música: una tarjeta de cristal
  derretida cuyos goterones crecen y sueltan gotas mientras suena una
  canción. Las gotas caen al fondo de la pantalla, salpican y se juntan en
  un líquido translúcido que se esparce y va llenando el escritorio, como un
  frasco, con olas, ondas donde caen las gotas y burbujas que suben. Se
  queda (incluso tras reiniciar) hasta que lo limpies: el botón "Limpiar"
  sobre el líquido, o "Limpiar el goteo" en el menú del widget o del
  escritorio. Su ritmo (lento, normal, rápido) está en el menú del widget.

## [0.1.56]

### English

- The user's picture on the power button, and in the session bubble, beats
  like a heart: two quick beats and a rest, swelling a little, glowing
  brighter and sending a ripple out of its ring. The bar redraws only while
  it beats.

### Español

- La foto del usuario en el botón de apagado, y en la burbuja de sesión,
  late como un corazón: dos latidos rápidos y una pausa; crece un poco,
  brilla más y suelta una onda desde su anillo. La barra solo se redibuja
  mientras late.

## [0.1.55]

### English

- New startup animation: meteors of light race into the middle and, when
  they hit, colour bursts out and floods the whole screen with a shock wave
  and sparks; the logo pops out of the hit and everything gives way to the
  shell. The app's name no longer shows, only the logo.

### Español

- Nueva animación de inicio: meteoritos de luz se lanzan hacia el centro y,
  al chocar, el color estalla y llena toda la pantalla con una onda expansiva
  y chispas; el logo sale del choque y todo da paso al shell. Ya no aparece
  el nombre de la aplicación, solo el logo.

## [0.1.54]

### English

- Startup animation: while Norbanner starts, streaks of light fall like
  meteors into its logo, light rays turn out of it and the screen flashes
  before the shell appears.
- Shutdown animation: "GAME OVER" through interference (colour split,
  jumping slices, scan lines, noise), then the screen switches off like an
  old tube before the computer shuts down. Both can be turned off in
  Settings → Appearance → Animations.
- The session bubble has smaller, coloured buttons with their names, and
  the main colour moved to Settings (quick colours beside the custom one).
- The light around the user's picture on the power button turns slowly.
- The volume mixer has a livelier look: a gradient badge, apps on tiles,
  glowing sliders, lit default devices and a segmented microphone meter.

### Español

- Animación de inicio: mientras Norbanner arranca, rayos de luz caen como
  meteoritos hacia su logo, salen destellos de él y la pantalla se ilumina
  antes de que aparezca el shell.
- Animación de apagado: "GAME OVER" entre interferencias (colores
  separados, franjas que saltan, líneas de barrido, ruido) y la pantalla se
  apaga como un televisor antiguo antes de que el equipo se apague. Ambas se
  pueden desactivar en Configuración → Apariencia → Animaciones.
- La burbuja de sesión tiene botones más pequeños, de colores y con su
  nombre; el color principal pasó a Configuración (colores rápidos junto al
  personalizado).
- La luz alrededor de la foto del usuario en el botón de apagado gira
  despacio.
- El mezclador de volumen se ve más vivo: insignia con degradado, apps en
  mosaicos, deslizadores que brillan, dispositivos predeterminados
  resaltados y un medidor de micrófono por segmentos.

## [0.1.53]

### English

- The panel of the app that is playing shows just its name, the ✕ to close
  it and the player; the player's bars always have room and move with the
  song, on every screen.
- The volume mixer lists the speakers and the microphones: a click makes
  one Windows' default. It also opens Windows' spatial sound setting and
  tests the microphone with a level bar (nothing is recorded or kept).
- The power button shows the user's picture. The pointer over it opens the
  session bubble beside it (a click keeps it open): who is signed in, sign
  out, shut down, sleep and restart in a row, and the system's main colour
  (the wallpaper's or one of eight). The session menu on the right edge is
  gone.

### Español

- El panel de la app que suena muestra solo su nombre, la ✕ para cerrarla y
  el reproductor; las barras del reproductor siempre tienen espacio y se
  mueven con la canción, en todas las pantallas.
- El mezclador de volumen lista los altavoces y los micrófonos: un clic
  hace uno el predeterminado de Windows. También abre el ajuste de sonido
  espacial de Windows y prueba el micrófono con una barra de nivel (no se
  graba ni se guarda nada).
- El botón de apagado muestra la foto del usuario. Al pasar el ratón por
  encima se abre la burbuja de sesión a su lado (un clic la deja abierta):
  quién ha iniciado sesión, cerrar sesión, apagar, suspender y reiniciar en
  fila, y el color principal del sistema (el del fondo de pantalla o uno de
  ocho). El menú de sesión del borde derecho ya no está.

## [0.1.52]

### English

- The panel beside a playing app's tile in the bar ends with a small
  player: the cover, the song and artist, the song's bars and the buttons.
- The times of the desktop music widget scale with the widget: a small
  player gets small numbers.

### Español

- El panel junto al icono de la app que suena en la barra termina con un
  reproductor pequeño: la portada, la canción y el artista, las barras de
  la canción y los botones.
- Los tiempos del widget de música del escritorio cambian de tamaño con el
  widget: un reproductor pequeño tiene números pequeños.

## [0.1.51]

### English

- The player buttons in an app's window panel are smaller.

### Español

- Los botones de reproducción del panel de ventanas de una app son más
  pequeños.

## [0.1.50]

### English

- Lyrics have two more sources: when lrclib.net has no synced version that
  fits the song, Norbanner looks it up on Better Lyrics' community lyrics
  (Unison) and on the Better Lyrics API, which time every word. With the
  lyrics island on, the song's title, artist, album and length are sent to
  them too.

### Español

- Las letras tienen dos fuentes más: cuando lrclib.net no tiene una versión
  sincronizada que cuadre con la canción, Norbanner la busca en las letras de
  la comunidad de Better Lyrics (Unison) y en la API de Better Lyrics, que
  sincronizan cada palabra. Con la isla de letras activada, también se les
  envían el título, el artista, el álbum y la duración de la canción.

## [0.1.49]

### English

- The panel that opens beside an app's tile in the bar now has the
  player's buttons (previous, play or pause, next) when that app is the one
  playing music, such as Spotify.

### Español

- El panel que se abre junto al icono de una app en la barra ahora tiene
  los botones de reproducción (anterior, reproducir o pausar, siguiente)
  cuando esa app es la que está sonando, como Spotify.

## [0.1.48]

### English

- Fixed maximized windows and apps opening at full-screen size under the
  bar and desktop frame: the hidden notification-area host now forwards
  AppBar shared memory into Explorer's process and returns its layout
  reply, so screen-edge reservations take effect properly.

### Español

- Corregido el problema por el que las ventanas y aplicaciones
  maximizadas se abrían al tamaño completo de la pantalla debajo de la
  barra y del marco del escritorio: el receptor oculto de iconos de
  bandeja ahora reenvía la memoria compartida de AppBar al proceso de
  Explorer y devuelve su respuesta, haciendo que la reserva de los
  bordes se aplique correctamente.

## [0.1.47]

### English

- Maximized windows fit inside the frame again instead of going under the
  bar and the frame (Brave's tabs were cut at the top): when Windows
  forgets the space reserved for the bar, Norbanner now registers it again
  instead of only asking for it, so it sticks.

### Español

- Las ventanas maximizadas vuelven a quedar dentro del marco en vez de
  meterse bajo la barra y el marco (las pestañas de Brave quedaban cortadas
  arriba): cuando Windows olvida el espacio reservado para la barra,
  Norbanner ahora lo registra de nuevo en vez de solo pedirlo, y se queda.

## [0.1.46]

### English

- Apps in the background apps bubble open like in Windows' tray: Open
  double-clicks the app's tray icon, and the menu has the app's own menu.
  Apps whose window only opens from their icon (such as a sound card's
  control panel) now open.
- Desktop icons and maximized windows no longer end up under the bar:
  when Windows drops the space reserved for it (after waking, a display
  change or another program), Norbanner reserves it again within a few
  seconds and lays the desktop out again.

### Español

- Las apps del globo de segundo plano se abren como en la bandeja de
  Windows: Abrir hace doble clic en el icono de la app, y el menú incluye
  el menú propio de la app. Las apps cuya ventana solo se abre desde su
  icono (como el panel de una tarjeta de sonido) ya se abren.
- Los iconos del escritorio y las ventanas maximizadas ya no quedan debajo
  de la barra: cuando Windows suelta el espacio reservado para ella (al
  despertar, al cambiar de pantalla o por otro programa), Norbanner lo
  vuelve a reservar en pocos segundos y reacomoda el escritorio.

## [0.1.45]

### English

- The dashboard's song in the cover style, as the music widget's: the
  cover fills a wider card with the title over it, a thin progress line
  and the controls. Settings → Panels → Music style switches back to the
  classic round cover.
- A click on a song's cover brings the open window of a Microsoft Store
  player (Spotify) forward instead of opening the app again.
- The front music widget shows the song's progress.
- The lyrics island keeps the Beautiful animation (it fell back to Sweep
  when the configuration loaded).

### Español

- La canción del panel superior con el estilo portada, como el widget de
  música: la carátula llena una tarjeta más ancha con el título encima,
  una línea fina de progreso y los controles. Configuración → Paneles →
  Estilo de la música vuelve a la carátula redonda clásica.
- Un clic en la portada de la canción trae al frente la ventana abierta
  de un reproductor de la Microsoft Store (Spotify) en lugar de abrir la
  app otra vez.
- El widget de música Portada muestra el progreso de la canción.
- La isla de letras conserva la animación Beautiful (volvía a Barrido al
  cargar la configuración).

## [0.1.44]

### English

- Wi-Fi panel: a click on the bar's network icon opens it beside the
  icon, with the networks around (signal, saved, open or secured), a
  password field for new ones (handed to Windows, never kept), connect,
  disconnect, forget and the radio's switch.
- Bluetooth panel: a click on the bar's Bluetooth icon shows the paired
  devices (connected first) and searches for new ones nearby; pair,
  remove, and connect or disconnect headphones and speakers.
- Volume mixer: a button under the volume slider opens a bubble with
  each app's volume on its own horizontal slider; a click on an app's
  icon mutes it.
- Each arrangement of screens keeps its own desktop: plugging a monitor
  in or out brings that arrangement's widgets back, and the first time
  they are fitted to the screens, inside them and without covering each
  other. The desktop menu can copy a layout to the other arrangements.
- A click on a song's cover (widgets and dashboard) brings its player
  forward.
- New music styles: Spectrum (bars of the song), Record (the whole disc)
  and Front (the cover fills the card). New notes styles: List, Sticky
  and Terminal.
- Side bubbles near the frame's top or bottom melt into it with a curve.
- The launcher's Settings gear breathes until Settings is first opened.
- A longer README with screenshots of the launcher, dashboard, desktop
  editor, menu and Settings.

### Español

- Panel de Wi-Fi: un clic en el icono de red de la barra lo abre a su
  lado, con las redes cercanas (señal, guardada, abierta o protegida), un
  campo de contraseña para las nuevas (va directa a Windows, no se
  guarda), conectar, desconectar, olvidar y el interruptor del Wi-Fi.
- Panel de Bluetooth: un clic en el icono de Bluetooth de la barra
  muestra los dispositivos vinculados (los conectados primero) y busca
  los nuevos cercanos; vincular, desvincular, y conectar o desconectar
  auriculares y altavoces.
- Mezclador de volumen: un botón bajo el volumen abre una burbuja con el
  volumen de cada app en su propio deslizador horizontal; un clic en el
  icono de una app la silencia.
- Cada configuración de pantallas guarda su propio escritorio: al
  conectar o desconectar un monitor vuelven los widgets de esa
  configuración, y la primera vez se ajustan a las pantallas, dentro de
  ellas y sin taparse. El menú del escritorio puede copiar un diseño a
  las demás configuraciones.
- Un clic en la portada de la canción (widgets y panel) trae al frente
  la app que la reproduce.
- Nuevos estilos de música: Espectro (barras de la canción), Disco (el
  vinilo entero) y Portada (la carátula llena la tarjeta). Nuevos estilos
  de notas: Lista, Pósit y Terminal.
- Las burbujas laterales cerca del borde superior o inferior del marco
  se funden con él en una curva.
- El engranaje de Ajustes del lanzador respira hasta que se abre
  Ajustes por primera vez.
- Un README más completo, con capturas del lanzador, el panel, el editor
  del escritorio, el menú y la configuración.

## [0.1.43]

### English

- Beautiful lyrics, for the lyrics widget and the island: large lines that
  glide on a spring like Apple Music, each word filling with light as it
  is sung, the lines around out of focus, three breathing dots through
  pauses and the cover's colours turning behind; drawn at 60 frames a
  second while a song plays.
- A desktop editor: a click chooses a widget and a glass inspector holds
  its style, colour (the theme's or twelve of your own), background, 3D
  tilt (shown live), font, parts, original size and removal.
- Liquid glass, a new background for every widget.
- Widgets on the bare wallpaper pick light or dark text to read over it,
  in either theme, and covers stay whole in every music style.
- Fonts you install on Windows join the widget fonts, and Faith
  Collapsing by nihilschiz ships with Norbanner.
- The background apps bubble shows only the icons, with a right-click
  menu to open, show in folder or close an app.
- Dragging icons lights the cells around the pointer brighter and
  farther, and the dragged icons look picked up.

### Español

- Letras Beautiful, para el widget de letra y la isla: líneas grandes que
  se deslizan con resorte como en Apple Music, cada palabra llenándose de
  luz al cantarla, las líneas de alrededor desenfocadas, tres puntos que
  respiran en las pausas y los colores de la carátula girando detrás; a
  60 imágenes por segundo mientras suena una canción.
- Un editor del escritorio: un clic elige un widget y un inspector de
  vidrio reúne su estilo, color (los del tema o doce propios), fondo,
  inclinación 3D (vista en vivo), fuente, partes, tamaño original y
  quitarlo.
- Vidrio líquido, un fondo nuevo para todos los widgets.
- Los widgets sobre el fondo de pantalla eligen texto claro u oscuro
  para leerse sobre él, en cualquier tema, y las carátulas se ven
  completas en todos los estilos de música.
- Las fuentes que instales en Windows se suman a las de los widgets, y
  Faith Collapsing de nihilschiz viene con Norbanner.
- La burbuja de apps en segundo plano muestra solo los iconos, con un
  menú de clic derecho para abrir, mostrar en la carpeta o cerrar.
- Al arrastrar iconos, las casillas alrededor del puntero se iluminan
  más y más lejos, y los iconos arrastrados se ven levantados.

## [0.1.42]

### English

- Lyrics come alive: the lyrics widget follows each word's timing with
  Karaoke (colour fills each word as it is sung), Pop, Wave, Neon and
  Typewriter effects, and each new line slides in. Long lines wrap and
  shrink to fit at the bottom instead of being cut.
- Desktop themes in Settings > Panels: Minimal, Neon, Magazine, Zen,
  Retro, Cyber 3D and Studio, each with its own colours, fonts, layout,
  tilt and hover effect, and the user's own, saved from the desktop.
- Music widgets move smoothly (the wave, the turning record, the
  equalizer), take the cover's colours as a soft blurred wash, and show
  the whole square cover, sharper.
- Each widget style has its own size, taken when it is chosen, and a
  minimum, so nothing looks cramped.
- Icons react to the pointer (lift, glow, a glass tile or nothing), and
  while they are dragged the cells around the pointer light up in a
  ripple, the one they will land in glowing.
- Clock and lyrics can use other fonts; folders take the theme's colours.

### Español

- La letra cobra vida: el widget de letra sigue el tiempo de cada
  palabra con los efectos Karaoke (el color llena cada palabra al
  cantarla), Pop, Ola, Neón y Máquina de escribir, y cada línea nueva
  entra deslizándose. Las líneas largas se ajustan y achican para caber
  abajo en vez de cortarse.
- Temas del escritorio en Ajustes > Paneles: Minimalista, Neón, Revista,
  Zen, Retro, Cyber 3D y Estudio, cada uno con sus colores, fuentes,
  distribución, inclinación y efecto, y los propios, guardados desde el
  escritorio.
- Los widgets de música se mueven con fluidez (la onda, el vinilo que
  gira, el ecualizador), toman los colores de la carátula como un velo
  difuminado y muestran la carátula cuadrada completa y más nítida.
- Cada estilo de widget tiene su propio tamaño, que toma al elegirlo, y
  un mínimo, para que nada se vea apretado.
- Los iconos reaccionan al pasar el ratón (elevar, brillo, tarjeta de
  vidrio o nada) y, al arrastrarlos, las casillas alrededor del puntero se
  iluminan en onda y la de destino brilla.
- El reloj y la letra pueden usar otras fuentes; las carpetas toman los
  colores del tema.

## [0.1.41]

### English

- Norbanner now has its own desktop, in place of Windows': it shows the
  wallpaper, the Desktop folder's files and shortcuts (placed at first
  where Windows had them) and widgets. It draws nothing while windows
  cover the screen. It can be turned off in Settings > Panels > Desktop.
- Widgets: clocks (digital, analog, stacked), music in five styles
  (Glass, Wave, Vinyl, Poster, Pill) with shuffle and repeat, synced
  lyrics, calendar, notes, system load and Claude Code's tokens (read
  from its local logs). Drag them anywhere; they never overlap, icons
  stay out from under them, and each one picks its style, the parts it
  shows, its colour, background and a 3D tilt from its menu. Edit mode
  adds them from a toolbar.
- Desktop icons: select several with a rectangle or Ctrl+click and move
  them together; sort them by name or type; or group them in boxes by
  category (guessed from what each item is, Steam and Epic games
  included), which can be moved, folded and given more columns.
- Right-click menus are drawn by Norbanner (rounded, in the theme's
  colours, with icons and submenus) and include Windows' own commands
  for files and the desktop: Open with, Send to, New, Paste...
- Some icons no longer show a white frame.

### Español

- Norbanner tiene ahora su propio escritorio en lugar del de Windows:
  muestra el fondo, los archivos y accesos directos de la carpeta
  Escritorio (al principio donde Windows los tenía) y widgets. No dibuja
  nada mientras las ventanas tapan la pantalla. Se puede desactivar en
  Ajustes > Paneles > Escritorio.
- Widgets: relojes (digital, analógico, apilado), música en cinco estilos
  (Cristal, Onda, Vinilo, Póster, Cápsula) con aleatorio y repetir, letra
  sincronizada, calendario, notas, uso del sistema y los tokens de Claude
  Code (leídos de sus registros locales). Se arrastran a cualquier lugar,
  nunca se encima uno sobre otro, los iconos no quedan debajo, y cada uno
  elige desde su menú estilo, partes que muestra, color, fondo e
  inclinación 3D. El modo edición los añade desde una barra.
- Iconos del escritorio: selección múltiple con un rectángulo o
  Ctrl+clic y moverlos juntos; ordenar por nombre o tipo; o agruparlos en
  cajas por categoría (deducida de qué es cada uno, juegos de Steam y Epic
  incluidos), que se pueden mover, contraer y ensanchar.
- Los menús de clic derecho los dibuja Norbanner (redondeados, con los
  colores del tema, iconos y submenús) e incluyen las opciones de Windows
  para archivos y el escritorio: Abrir con, Enviar a, Nuevo, Pegar...
- Algunos iconos ya no muestran un marco blanco.

## [0.1.40]

### English

- Apps can be pinned to the bar: right-click an app in the bar or the
  launcher and choose "Pin to bar" or "Unpin from bar". The bar starts
  with Windows' taskbar pins and keeps its own list from the first change.
- The same menu opens a new window of an open app or closes its windows.

### Español

- Las apps se pueden fijar en la barra: clic derecho sobre una app de la
  barra o del lanzador y elige "Fijar en la barra" o "Desfijar de la
  barra". La barra empieza con los fijados de la barra de Windows y lleva
  su propia lista desde el primer cambio.
- El mismo menú abre una ventana nueva de una app abierta o cierra sus
  ventanas.

## [0.1.39]

### English

- Windows' brightness indicator no longer flickers over the shell either:
  instead of hiding it once it shows, Norbanner makes it fully
  transparent, so it no longer appears at all, for brightness or volume.
  It comes back as usual when Norbanner's sliders are off or Norbanner
  closes.

### Español

- El indicador de brillo de Windows tampoco parpadea ya sobre el shell: en
  lugar de ocultarlo cuando aparece, Norbanner lo vuelve totalmente
  transparente, así que ya no aparece en absoluto, ni con el brillo ni
  con el volumen. Vuelve a verse como siempre cuando los controles de
  Norbanner están desactivados o Norbanner se cierra.

## [0.1.38]

### English

- Windows' volume indicator no longer flickers with keyboards whose media
  keys Windows receives through a driver or its HID service (most
  multimedia keyboards): 0.1.37 only took keys typed directly.

### Español

- El indicador de volumen de Windows ya no parpadea con teclados cuyas
  teclas multimedia llegan a Windows a través de un controlador o de su
  servicio HID (la mayoría de teclados multimedia): la 0.1.37 solo
  tomaba las teclas pulsadas directamente.

## [0.1.37]

### English

- Windows' volume indicator no longer flickers over the shell: while
  Norbanner's sliders are on, the volume keys go straight to the shell,
  which changes the volume itself, so Windows has nothing to show. The
  keys move by the step set in Settings (5 % unless changed).
- Quick presses or a held volume key no longer skip steps, and changing
  the volume unmutes, as Windows' keys do.
- Releases are published as soon as they are built, so the in-app update
  and the download link get them right away.

### Español

- El indicador de volumen de Windows ya no parpadea sobre el shell:
  mientras los controles de Norbanner están activos, las teclas de volumen
  van directo al shell, que cambia el volumen él mismo, y Windows no tiene
  nada que mostrar. Las teclas avanzan el paso elegido en Configuración
  (5 % si no se cambia).
- Las pulsaciones rápidas o una tecla de volumen sostenida ya no se saltan
  pasos, y cambiar el volumen quita el silencio, como las teclas de
  Windows.
- Las versiones se publican en cuanto se compilan, así que la
  actualización desde la app y el enlace de descarga las reciben de
  inmediato.

## [0.1.36]

### English

- A bubble tells you when a newer Norbanner is out: once a day, while you
  are away, Settings looks for one in the background. The bubble at the
  bar's lower end shows the version; Install opens Settings to install it,
  and ✕ keeps that version quiet. With automatic updates on, it installs
  by itself as before. The shell itself still never touches the network.

### Español

- Un globo avisa cuando sale una versión nueva de Norbanner: una vez al
  día, mientras no estás, Configuración la busca en segundo plano. El globo
  en el extremo inferior de la barra muestra la versión; Instalar abre
  Configuración para instalarla, y ✕ deja de avisar de esa versión. Con
  las actualizaciones automáticas activadas, se instala sola como antes.
  El shell sigue sin conectarse a la red.

## [0.1.35]

### English

- Windows' own volume and brightness indicator no longer pops up over the
  shell: while Norbanner's sliders are on, they show the level instead,
  brightness keys included.
- The lyrics and the song's progress no longer jump when pausing or
  resuming Spotify (and other players that report their position only on
  a seek, play or pause).
- Lyrics prefer the version timed on the very recording that plays: one as
  long as the song wins over versions a few seconds off, which may have a
  different intro.
- Dark themes outline the frame and the drawers with a thin line, so they
  stand out from dark windows and wallpapers.
- With several screens, each one's brightness is read again correctly.

### Español

- El indicador de volumen y brillo de Windows ya no aparece sobre el shell:
  mientras los controles de Norbanner están activos, ellos muestran el
  nivel, también con las teclas de brillo.
- La letra y el progreso de la canción ya no saltan al pausar o reanudar
  Spotify (y otros reproductores que solo informan su posición al saltar,
  reproducir o pausar).
- La letra prefiere la versión sincronizada con la grabación que suena: una
  que dura lo mismo que la canción gana a versiones unos segundos más
  largas o cortas, que pueden tener otra introducción.
- Los temas oscuros dibujan una línea fina en el borde del marco y los
  cajones, para que se distingan de ventanas y fondos oscuros.
- Con varias pantallas, el brillo de cada una se vuelve a leer bien.

## [0.1.34]

### English

- Popular songs get their lyrics: the lyrics service answers a search with
  every version of the song, often over 512 KB, and answers that large were
  rejected as failures. They are accepted now.
- The word sweep keeps pace with slow lines: a line is spread over most of
  the time until the next one instead of an assumed reading speed, which
  ran ahead of the voice.

### Español

- Las canciones populares ya tienen letra: el servicio de letras responde a
  una búsqueda con todas las versiones de la canción, a menudo más de
  512 KB, y las respuestas tan grandes se descartaban como fallos. Ahora se
  aceptan.
- El barrido de palabras sigue el ritmo de los versos lentos: el verso se
  reparte en casi todo el tiempo hasta el siguiente en lugar de una
  velocidad de lectura supuesta, que se adelantaba a la voz.

## [0.1.33]

### English

- Songs no longer stay without lyrics after a network hiccup: a lookup that
  could not reach the service is tried again every few seconds while the
  song plays, instead of counting as "no lyrics" for the whole session.
- The volume and brightness sliders on the right now include brightness
  for a laptop's built-in screen (external monitors keep using DDC/CI).
- The tray button in the bar opens the background apps bubble instead of
  Windows' tray, and the bubble's arrow to Windows' tray is gone.

### Español

- Las canciones ya no se quedan sin letra después de un fallo de red: una
  búsqueda que no pudo llegar al servicio se reintenta cada pocos segundos
  mientras suena la canción, en lugar de contar como "sin letra" toda la
  sesión.
- Los deslizadores de volumen y brillo de la derecha incluyen ahora el
  brillo de la pantalla integrada de los portátiles (los monitores externos
  siguen usando DDC/CI).
- El botón de la bandeja de la barra abre la burbuja de apps en segundo
  plano en lugar de la bandeja de Windows, y se quitó la flecha de la
  burbuja que llevaba a la bandeja de Windows.

## [0.1.32]

### English

- The lyrics island finds lyrics for more songs. Music video titles such as
  "Song (Official Video)" or "Artist - Song", and guest lists in the
  artist, are cleaned before the search, and a general search follows when
  the first finds nothing.
- Songs whose length differs from every version the service has (a video
  with a longer intro, a radio edit) now use the closest version up to
  20 seconds away instead of showing no lyrics; scrolling over the island
  corrects the timing if needed.

### Español

- La isla de letras encuentra la letra de más canciones. Los títulos de
  videoclips como «Canción (Official Video)» o «Artista - Canción», y las
  listas de invitados en el artista, se limpian antes de buscar, y si la
  primera búsqueda no encuentra nada se hace una búsqueda general.
- Las canciones cuya duración no coincide con ninguna versión del servicio
  (un videoclip con una intro más larga, una versión de radio) usan ahora
  la versión más cercana hasta 20 segundos de diferencia en lugar de no
  mostrar letra; girar la rueda sobre la isla corrige el tiempo si hace
  falta.

## [0.1.31]

### English

- The lyrics sweep no longer runs ahead of the voice: it moves through each
  word at the song's own position, from its start to the next word's,
  instead of filling it as soon as it starts. Lines appear 80 ms early
  instead of 200 ms.
- Apps in the tray bubble can be closed: hover one and press its ✕. The
  app is asked to close first; if it is still running three seconds later
  (tray apps often only hide), it is ended.

### Español

- El barrido de la letra ya no se adelanta a la voz: avanza dentro de cada
  palabra según la posición real de la canción, desde que empieza hasta que
  empieza la siguiente, en lugar de rellenarla en cuanto empieza. Los versos
  aparecen 80 ms antes en lugar de 200 ms.
- Las apps de la burbuja de la bandeja se pueden cerrar: pasa el puntero por
  una y pulsa su ✕. Primero se le pide que se cierre; si a los tres segundos
  sigue en marcha (las apps de la bandeja a menudo solo se esconden), se
  finaliza.

## [0.1.30]

### English

- The dashboard's size can be set in Settings → Panels (70–150 %).
- Lyrics stay in time after a song change: the lookup waits until the
  player reports the song's length, so another recording's timings are no
  longer taken and kept.
- Four lyrics animations, in Settings → Panels: sweep (word by word fill),
  word (the word being sung lights up), line (whole lines slide) and fade.
  The lyrics island can also be switched on or off there.
- Hovering the tray button opens a bubble with the apps running in the
  background. A click brings the app forward or opens it again; the last
  button opens Windows' tray, where each icon's own menu is.

### Español

- El tamaño del panel superior se ajusta en Configuración → Paneles
  (70–150 %).
- La letra sigue a tiempo después de cambiar de canción: la búsqueda espera
  a que el reproductor informe de la duración, así que ya no se toman ni se
  guardan los tiempos de otra grabación.
- Cuatro animaciones para la letra, en Configuración → Paneles: barrido
  (relleno palabra por palabra), palabra (se ilumina la que se canta), verso
  (versos enteros que suben) y fundido. Allí también se activa o desactiva
  la isla de letras.
- Al pasar el puntero por el botón de la bandeja se abre una burbuja con las
  apps en segundo plano. Un clic trae la app al frente o la vuelve a abrir;
  el último botón abre la bandeja de Windows, donde está el menú de cada
  icono.

## [0.1.29]

### English

- The windows panel shows a picture of each window beside its title,
  taken when the panel opens (minimized windows show the app's icon).
- Closing a window from the panel takes it off the list, and the panel
  closes with the app's last window instead of staying until the pointer
  leaves.
- The lyrics island shows only on the bare desktop: it tucks away while an
  app is in front and comes back with the desktop.
- The island shows the song's title and artist, small, beside a wave that
  moves while the song plays.

### Español

- El panel de ventanas muestra una imagen de cada ventana junto a su
  título, tomada al abrirse el panel (las ventanas minimizadas muestran el
  icono de la app).
- Cerrar una ventana desde el panel la quita de la lista, y el panel se
  cierra con la última ventana de la app en lugar de quedarse hasta que el
  puntero sale.
- La isla de letras solo aparece en el escritorio: se recoge mientras hay
  una app al frente y vuelve con el escritorio.
- La isla muestra el título y el artista de la canción, en pequeño, junto a
  una onda que se mueve mientras suena.

## [0.1.28]

### English

- The lyrics island keeps time with the song. Lyric services hold several
  volunteer timings of the same recording that can disagree by seconds;
  Norbanner now takes the one most of them agree on, using the song's
  album to break ties.
- A sweep of colour fills the line word by word as it is sung.
- Scrolling over the island moves the lyrics earlier or later by a quarter
  second, remembered for that song until the shell restarts.

### Español

- La isla de letras va al ritmo de la canción. Los servicios de letras
  guardan varias sincronizaciones de la misma grabación hechas por
  voluntarios que pueden diferir en segundos; Norbanner toma ahora aquella
  en la que más coinciden, y usa el álbum de la canción para desempatar.
- Un barrido de color rellena el verso palabra por palabra a medida que se
  canta.
- Girar la rueda del ratón sobre la isla adelanta o atrasa la letra un
  cuarto de segundo, y se recuerda para esa canción hasta reiniciar la
  shell.

## [0.1.27]

### English

- Lyrics island: a small island at the top shows the line of the playing
  song as it is sung, with a short slide between lines. Turn it on or off
  with the note button in the dashboard's media card; bringing the pointer
  to the top still opens the full dashboard over it. Off by default: when
  on, the song's title, artist and length are sent to lrclib.net to find
  its synced lyrics. Songs without synced lyrics show no island.
- `norbanner shell lyrics toggle` switches it from scripts.

### Español

- Isla de letras: una isla pequeña arriba muestra el verso de la canción que
  suena a medida que se canta, con un deslizamiento corto entre versos. Se
  activa o desactiva con el botón de la nota en la tarjeta de música del
  panel; al llevar el puntero arriba se sigue abriendo el panel completo
  encima. Apagada por defecto: al activarla, el título, el artista y la
  duración de la canción se envían a lrclib.net para buscar su letra
  sincronizada. Las canciones sin letra sincronizada no muestran la isla.
- `norbanner shell lyrics toggle` la activa o desactiva desde scripts.

## [0.1.26]

### English

- Settings reads well in light mode: titles and labels are dark, the
  Norbanner logo sits on a dark tile, and the selected options stand out.
  The scrollbar and dropdowns follow the light scheme too.

### Español

- Configuración se lee bien en modo claro: los títulos y textos salen
  oscuros, el logo de Norbanner va sobre una placa oscura y las opciones
  seleccionadas se distinguen. La barra de desplazamiento y los
  desplegables también siguen el tema claro.

## [0.1.25]

### English

- On the bare desktop, with no app in front, the bar shows "Norbanner"
  instead of an empty space.

### Español

- En el escritorio, sin ninguna app al frente, la barra muestra "Norbanner"
  en lugar de un espacio vacío.

## [0.1.24]

### English

First public release of Norbanner.

- A Caelestia-style desktop shell for Windows. A frame surrounds every screen
  with a vertical bar on the left; drawers melt out of the frame: a dashboard
  at the top (clock, calendar, resources, media), a launcher at the bottom
  (apps, `>` commands, calculator, wallpapers, colour variants), the session
  menu and volume and brightness sliders on the right. Maximized windows stay
  inside the frame.
- The whole shell is coloured with Material You from the wallpaper. Changing
  the wallpaper in any way (Windows Settings, a slideshow, Spotlight, another
  app, Norbanner) recolours the shell to match, without a flash of the
  default colours.
- Virtual desktops appear as workspaces in the bar, with the apps open on
  each one; the window list beside an app has a close button on each row.
  Tapping the Windows key on its own opens the launcher.
- `shell.json` configuration with live reload, and `norbanner shell …`
  commands for scripts.
- Settings app with wallpaper and style, bar, panels, appearance and general
  pages, in the shell's own colours, in eight languages. It picks the bar
  logo with Windows' file dialog (with a preview) and sets how many apps each
  workspace shows.
- Wallpaper gallery with six wallpapers, and "From my PC" to set any image on
  the computer as the wallpaper.
- Updates come from github.com/NobodyNot543/Norbanner, signed with
  Norbanner's own key.

### Español

Primera versión pública de Norbanner.

- Una shell de escritorio estilo Caelestia para Windows. Un marco rodea cada
  pantalla con una barra vertical a la izquierda; los paneles se funden hacia
  fuera del marco: un panel arriba (reloj, calendario, recursos, multimedia),
  un lanzador abajo (apps, comandos con `>`, calculadora, fondos, variantes de
  color), el menú de sesión y los deslizadores de volumen y brillo a la
  derecha. Las ventanas maximizadas quedan dentro del marco.
- Toda la shell toma sus colores del fondo con Material You. Cambiar el fondo
  de cualquier forma (Configuración de Windows, una presentación, Spotlight,
  otra app, Norbanner) vuelve a colorear la shell para que combine, sin pasar
  por los colores por defecto.
- Los escritorios virtuales aparecen como espacios de trabajo en la barra,
  con las apps abiertas en cada uno; la lista de ventanas junto a una app
  tiene un botón para cerrar cada ventana. Tocar la tecla Windows sola abre
  el lanzador.
- Configuración `shell.json` que se aplica al momento, y comandos
  `norbanner shell …` para scripts.
- App de Configuración con páginas de fondo y estilo, barra, paneles,
  apariencia y general, con los colores de la shell, en ocho idiomas. Elige
  el logo de la barra con el diálogo de Windows (con vista previa) y decide
  cuántas apps se ven por escritorio.
- Galería con seis fondos, y "Desde mi PC" para poner como fondo cualquier
  imagen del equipo.
- Las actualizaciones llegan desde github.com/NobodyNot543/Norbanner,
  firmadas con la clave propia de Norbanner.
