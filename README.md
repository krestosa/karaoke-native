# Karaoke Native 0.17

Monitor de micrófonos para Windows 11 x64. La interfaz distribuida usa WinUI 3 real (Windows App SDK 1.8, .NET 8) y una biblioteca Rust con WASAPI directo y servidor LAN. Karaoke.exe es un único archivo distribuible autocontenido: el runtime se extrae automáticamente al primer arranque, sin instalador.

## Uso
- Activá el botón circular central para escuchar el micrófono local. El engranaje permite elegir dispositivos con los streams detenidos.
- Pulsá el icono QR para activar el servidor local y escaneá el código con Chrome actualizado (Chromium 147+ para WebSocket Local Network Access).
- Abrí la página HTTPS, pulsá Activar micrófono y permití micrófono y acceso a la red local. PC y teléfonos deben estar en la misma red privada de confianza.
- Hasta cuatro teléfonos, además de la entrada PC. El visualizador combina los niveles de actividad local y Wi-Fi; el mezclador muestra los niveles de cada fuente.
- La página requiere Internet al cargar desde GitHub Pages. El audio se transmite directamente por LAN; no va a GitHub. No se garantiza compatibilidad con Safari ni navegadores antiguos.

## Redes y seguridad
Página pública: https://krestosa.github.io/karaoke-mic/ (repositorio separado, solo frontend). WebSocket TCP 43822, restringido a IPv4 privada y Origin https://krestosa.github.io. No usa TLS en la conexión LAN, pero cada bloque PCM se cifra y autentica con AES-256-GCM; la clave aleatoria de sesión se incluye únicamente en el fragmento del QR y nunca se envía al servidor remoto ni por el socket. El servidor envía un desafío aleatorio por conexión y comprueba prueba de conocimiento de clave antes de admitir audio. Cada secuencia usa un nonce distinto; se rechazan repeticiones, paquetes alterados y clientes adicionales. Se limita tamaño de paquetes, conexiones y tasa. No se graba audio. Usar redes confiables, no compartir el QR. Un atacante activo de LAN puede interrumpir o retransmitir tráfico; no se garantiza autenticidad de mensajes de estado sin cifrar.

Sin certificados locales, APK ni Android SDK. No se alteran firewall, router ni permisos de seguridad. Si Windows bloquea la conexión, autorizar Karaoke.exe en la red de confianza. No abrir puertos a Internet.

PCM mono 48 kHz sin compresión, bloques de 10 ms. AudioWorklet conectado directamente a un Web Worker por MessageChannel: transporte y cifrado fuera de la interfaz. El servidor mantiene colas acotadas, TCP_NODELAY y temporización multimedia de Windows. Se descarta una cola vencida en lugar de aumentar indefinidamente el retardo. Los indicadores muestran RTT de aplicación, profundidad de las colas del receptor y bloques descartados o ausentes (no latencia acústica de extremo a extremo). La latencia real depende del navegador, Wi-Fi y audio de PC; no se midió físicamente. Audio directo sin puerta de ruido ni filtros neuronales.

## Interfaz nativa

La ventana se implementa en ui/ con controles XAML de Microsoft: TitleBar, Button, Slider, ToggleSwitch, ComboBox, ContentDialog, Flyout y ScrollViewer. MicaBackdrop nativo, acento del sistema y estados de interacción del tema. El visualizador se dibuja con formas XAML y reloj fijo, sin panel ni marcador vertical. La ventana inicia en modo normal, 410 × 325 DIP, redimensionable; el switch de flotación activa el estilo de herramienta; la marca WS_EX_TOOLWINDOW permite a DeskPilot excluirla del mosaico. Configuración y mezcla son flyouts; el QR usa un diálogo modal. Cada fuente tiene un slider de volumen y un medidor de entrada. Se eliminó la antigua interfaz egui del ejecutable Rust; éste queda como banco de pruebas de consola.

## Compilación de la aplicación

Requiere Rust MSVC y .NET SDK 8 en la máquina de desarrollo. Ejecutar build.ps1 desde el repositorio, que compila el motor y publica el único EXE en target/winui-publish/Karaoke.exe. La aplicación no requiere instalar .NET ni Windows App SDK; el runtime autocontenido extrae sus dependencias al directorio de extracción administrado por .NET. No se usa WebView.

## Pruebas
cargo fmt --check
cargo test --release --locked -- --nocapture
cargo build --release --locked
target/release/karaoke-native.exe --audio-test
target/release/karaoke-native.exe --audio-test-direct
target/release/karaoke-native.exe --period-test
target/release/karaoke-native.exe --lan-test
node tests/browser-smoke.mjs target/release/karaoke-native.exe <ruta Chromium>
node tests/phone-smoke.mjs target/release/karaoke-native.exe <ruta adb.exe> (teléfono conectado, Brave visible; usa salida silenciada y detiene la captura al terminar)

El test del navegador visita GitHub Pages realmente, concede permisos ordinarios en un perfil aislado, usa audio sintético y verifica recepción de PCM en Rust y cierre. No ignora errores de certificado. Pruebas de cuatro clientes sintéticos, clave incorrecta, quinto cliente rechazado, manipulación de paquetes y cierre. El audio de prueba va a salida silenciada. Se verificó captura y conexión en Moto G84 5G con Brave mediante ADB. En la prueba 0.8 se recibieron 1089 bloques, se procesaron 1077 y quedaron 12 en cola; 2 bloques ausentes, 0 tardíos, 0 underruns de salida. RTT observado 9 ms; separación máxima entre llegadas 106 ms. La cola adaptativa conserva ráfagas de hasta 120 ms de objetivo y tiene límite absoluto de 160 ms. Estos valores no representan latencia acústica total; no se ha medido latencia acústica ni se ha evaluado subjetivamente el canto. No se probó iOS.

## Historial de versiones (las descripciones anteriores a 0.17 no reflejan el DSP actual)

### Límites de latencia medidos (0.9)

IAudioClient3::GetSharedModeEnginePeriod: entrada y salida predeterminadas a 48 kHz, mínimo compartido 480 frames = 10 ms en ambos dispositivos. No se modificó el modo compartido ni se instaló un driver. Esto impide garantizar 1 ms de extremo a extremo. El modo directo no añade un bloque de retardo DSP; no elimina el período del controlador ni las colas de transporte. AudioWorklet solicita un sink silencioso con latencyHint de 5 ms, con fallback al contexto interactivo. En una prueba física con Brave en Moto G84: 1049 bloques recibidos, 1043 reproducidos y el resto en cola al finalizar, 0 faltantes, 0 tardíos, 0 underruns, 0 descartes de salida, RTT observado 17 ms, separación máxima entre llegadas 45 ms, cola LAN 50 ms y de salida 16 ms. Una variante experimental de captura directa de pista obtuvo 103 ms de separación máxima y 14 descartes; se revirtió. Las métricas de colas y RTT no equivalen a latencia acústica total. Rust/WASM no modificaría los períodos del controlador ni del navegador.

## Umbral real y baja latencia (0.10)

El deslizador principal ahora ajusta un umbral de RMS en dBFS (ventanas de 5 ms, el extremo izquierdo lo desactiva). Cada ventana por debajo del umbral se silencia exactamente; no hay hold que permita que continúe el fondo cuando se cierra. La entrada y salida muestran el mayor RMS de las ventanas procesadas en el último intervalo, antes de la ganancia de escucha; en LAN el mayor RMS entre los micrófonos. La puerta se aplica por micrófono antes de mezclar. El deslizador RNNoise es independiente; su valor inicial es 65% y el umbral inicial es -42 dBFS. No se puede garantizar suprimir voces o ruidos que superen el umbral, y el RNNoise puede afectar canto sostenido. Cuando RNNoise y umbral están desactivados, la ruta DSP es inmediata; el umbral agrega hasta una ventana de 5 ms en la ruta PC directa y el modelo neural conserva su ventana.

El receptor ahora produce audio según la ocupación de la cola consumida por WASAPI; no usa un reloj de reproducción de red independiente. El jitter adaptativo disminuye su objetivo gradualmente al estabilizarse la red y reduce el exceso sostenido. La opción Priorizar baja latencia limita el objetivo a 2–3 bloques de 10 ms y la cola por micrófono a 4 bloques (hasta 3 antes de reproducir), descartando audio atrasado. En pruebas de aproximadamente 11 s con Moto G84: estable, 1110 bloques recibidos, 1 ausente + 1 descartado, sin underruns de salida, RTT 9 ms, cola LAN+salida observada en el móvil 89 ms; baja latencia, 1113 bloques recibidos, 10 ausentes + 23 descartados, sin underruns, RTT 9 ms, cola combinada 39 ms. No son medidas acústicas ni garantías de rendimiento. Para probar baja latencia: añadir fast como cuarto argumento del script phone-smoke.mjs. Para comprobar el umbral de PC: --audio-test-gate. El test --lan-test incluye comprobación de cierre y reapertura por umbral real.

## Migración 0.11

Los IDs de fuentes Wi-Fi son únicos por sesión y las entradas se eliminan al desconectarse; la UI actualiza el mezclador horizontal. El motor expone una ABI C de propiedad explícita y se usa desde el dispatcher WinUI. El botón central activa/desactiva el micrófono de PC; el botón QR inicia la recepción Wi-Fi y el diálogo permite detenerla. Las pruebas LAN verifican independencia de ganancia y puerta de ruido entre cuatro fuentes. La latencia del transporte no cambia por la migración de interfaz.

## Interfaz 0.12

El mezclador presenta dos sliders por fuente: volumen y cancelación. Cancelación establece un umbral RMS real de -60 a 0 dBFS y, de forma monotónica, la intensidad de RNNoise mediante 1-(1-v)^3. El extremo izquierdo desactiva ambos filtros; el extremo derecho puede cerrar incluso la voz. El nivel de entrada y el filtrado se muestran en dos medidores de solo lectura, con la misma escala de dBFS. No se integra Krisp: su SDK exige licencia comercial. QR y ajustes a la izquierda; pantalla completa y mezclador a la derecha. El botón de pantalla completa alterna la presentación y restaura el tamaño anterior; F11 también permite alternar.

## Ventana y visualizador 0.13

Ventana normal por defecto, con barra de tareas y selector de aplicaciones. El switch Ventana flotante activa topmost y el estilo de herramienta para el compositor; al desactivarlo retorna al modo normal. Pantalla completa usa FullScreenPresenter de Windows App SDK, con restauración de la presentación, posición, tamaño y flotación previos. Los controles de iconos usan el estilo sutil de WinUI con fondos transparentes y recursos de hover dependientes del tema. El visualizador utiliza SpriteVisual y animaciones de Windows Composition; no ejecuta un render XAML por fotograma. WM_TIMER mantiene las actualizaciones de audio/visualización durante el bucle modal de movimiento de Win32. No cambia el procesamiento de audio ni el protocolo web.

## Visualizador y supresión 0.14

La onda es un único trazo conectado con historial circular persistente; mover o redimensionar no reinicia el historial. La traslación de la curva usa Composition, y el dibujo siempre cubre ambos bordes del área recortada. El botón central mantiene fondo circular gris en reposo, gris más claro al pasar el cursor y el acento del sistema al activar. Los cuatro botones secundarios mantienen fondo transparente en reposo. Se conserva la ventana normal por defecto y el switch de flotación.

RNNoise sigue siendo el filtro distribuido. Se interpola la ganancia del postfiltro entre extremos de cada bloque en vez de calcular powf por cada muestra, y se incrementa moderadamente la proporción filtrada en ventanas de baja confianza de voz, sin añadir bloques de retardo. Sonora 0.3.0 (WebRTC NS) es solo dependencia de pruebas. Comparación sintética de 4 s: ruido blanco, RNNoise al máximo -40.6 dB y WebRTC VeryHigh -23.1 dB; tiempo promedio aproximado por bloque de 10 ms, 0.031-0.033 ms y 0.015-0.016 ms respectivamente en la PC de desarrollo. RNNoise a intensidad interna 65%: -15.3 dB en ruido blanco y -0.98 dB de ganancia de una señal armónica sintética modulada, contra -22 dB con WebRTC VeryHigh. No son mediciones de canto real ni garantías para cualquier ruido; los niveles de intensidad de ambos algoritmos no son equivalentes. El umbral exacto de silencio sigue activo y el slider cero conserva bypass directo. No se encadenan dos filtros ni se agrega AEC sin una referencia de reproducción.

## Visualizador y flotación 0.15

Se recupera el visualizador de barras puntuales con paso uniforme de 4.5 DIP y margen lateral. Una fase cíclica única de Windows Composition mueve las posiciones mediante Mod; la reaparición ocurre fuera del área visible. Las alturas se actualizan en las barras recicladas y el historial circular se conserva al mover o redimensionar. Una ABI binaria acotada a 512 valores lee los niveles directamente del ring buffer de audio, sin JSON ni bloqueo del registro de fuentes. Durante el bucle de movimiento WM_TIMER/WM_MOVING/WM_SIZING actualizan solo la onda; la interfaz y las métricas se refrescan a 100 ms fuera del arrastre. Se solicita un commit de composición asíncrono durante el movimiento, con uno pendiente como máximo. El switch de flotación conserva la prioridad topmost tanto en ventana normal como en pantalla completa nativa, sin cambiar el estado predeterminado normal.

Verificación en Windows 1920×1080: la transición 410×325 → 1920×1080 → 410×325 mantuvo topmost en los tres estados. Con el micrófono activo y volumen de salida cero, el ensayo de arrastre registró siete posiciones y 40 capturas distintas (mínimo 69 barras en 310 píxeles, paso máximo 5 píxeles, 36 perfiles distintos en el extremo derecho); no alcanzó el objetivo de 20 posiciones. La prueba complementaria de 40 desplazamientos nativos SetWindowPos registró 40 posiciones, 40 perfiles distintos y 40 perfiles distintos en el extremo derecho; mínimo 69 barras, paso máximo 5 px, llamadas de movimiento 5.08 ms de media y 12.09 ms máximo. Las mediciones no equivalen a una garantía de frecuencia de presentación o latencia acústica. 16 pruebas de biblioteca y 15 del banco de diagnóstico aprobadas. No se altera el DSP ni el protocolo LAN.

## Audio directo 0.16

Se eliminan RNNoise/nnnoiseless y Sonora, incluidas las dependencias de pruebas. Todas las fuentes pasan por una ruta directa con el deslizador de ruido en cero (valor inicial); no existe un modelo neuronal ni un bloque de retardo DSP. El deslizador solo activa una puerta RMS de 48 muestras (1 ms a 48 kHz); se silencia la ventana completa bajo el umbral. No separa ruido y voz simultáneos. Se mantiene el protocolo LAN, el visualizador y WinUI 3.

En salida PC, el arranque limita la acumulación provocada por el primer bloque de WASAPI, y la corrección de reloj acelera la convergencia de la cola a un período más un margen pequeño. No se aplican estos cambios de cola a la salida LAN. Pruebas físicas con entrada y salida predeterminadas, volumen de monitor en cero: período compartido mínimo de 10 ms (entrada 48 kHz, salida 44.1 kHz). En 4 segundos de régimen medido tras 1.5 segundos de arranque: audio directo cola media 14.12 ms, máxima 17.92 ms, remanente medio después del callback 4.10 ms; puerta activa cola media/máxima 12.50 ms, remanente 2.50 ms. Ambas pruebas: cero descartes, underruns o muestras de silencio insertadas en régimen; hubo descartes de audio durante el arranque en una prueba y se retiró el backlog inicial. Son medidas de cola de software, no latencia acústica. Las 10 pruebas de biblioteca y 9 del banco de diagnóstico pasaron; las pruebas sustituyen los casos de filtros eliminados. No se ha repetido la prueba acústica ni el ensayo en un móvil físico.

## Audio directo y bordes del visualizador 0.17

Se elimina la puerta RMS, tanto de PC como LAN, y su control en WinUI/ABI. La captura se entrega al ring buffer sin agrupación de DSP; se mantiene el remuestreo necesario y la ganancia de salida. La cola local busca un período de salida más un margen del 10%; no se cambia la cola LAN. El visualizador mantiene barras recicladas, amplía la zona oculta de reciclaje y desvanece ambos extremos para evitar barras recortadas o reaparecidas en el borde visible. Se conserva WinUI 3 y el estado de flotación.

Prueba de dispositivos: entrada USB Condenser Microphone (48 kHz), salida TAGWOOD-66 (44.1 kHz). GetSharedModeEnginePeriod devuelve mínimo de 10 ms en ambos y GetDevicePeriod mínimo exclusivo de 3 ms. Realtek ASIO instalado no constituye una ruta directa comprobada para estos dos dispositivos; no se abrió en exclusiva ni se cambió el controlador. No hay garantía de 1 ms acústico. Dos pruebas de 4 s de régimen, volumen de salida cero: cola media 12.24/10.99 ms y remanente tras el callback 2.23/0.99 ms, cero descartes, underruns o silencios insertados en régimen. Se retiraron 432 muestras del backlog de arranque. Estos datos no miden la latencia acústica. Siete pruebas de biblioteca y siete del banco de diagnóstico aprobadas, prueba LAN de cuatro fuentes con ganancias independientes y prueba WinUI en un directorio con solo el EXE: 24 posiciones de ventana y 24 perfiles distintos, mínimo 69 barras en 310 px, separación máxima 5 px. El ensayo no certifica todos los estados de movimiento o todos los niveles acústicos.
