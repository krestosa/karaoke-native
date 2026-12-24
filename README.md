# Karaoke Native 0.10

Monitor de micrófonos portátil para Windows 11 x64. Un único Karaoke.exe, Rust/egui, WASAPI, RNNoise integrado, Mica real mediante DWM y ventana flotante para DeskPilot. La interfaz de escritorio recrea geometría y estados de controles WinUI 3; no requiere Windows App SDK, WebView, ni runtimes de terceros.

## Uso
- Activá PC para escuchar el micrófono local. Ajustes permite elegir dispositivos con los streams detenidos.
- En Wi-Fi, activá servidor local y escaneá el QR con Chrome actualizado (Chromium 147+ para WebSocket Local Network Access).
- Abrí la página HTTPS, pulsá Activar micrófono y permití micrófono y acceso a la red local. PC y teléfonos deben estar en la misma red privada de confianza.
- Hasta cuatro teléfonos, además de la entrada PC. Cuando ambos modos están activos el visualizador corresponde a PC.
- La página requiere Internet al cargar desde GitHub Pages. El audio se transmite directamente por LAN; no va a GitHub. No se garantiza compatibilidad con Safari ni navegadores antiguos.

## Redes y seguridad
Página pública: https://krestosa.github.io/karaoke-mic/ (repositorio separado, solo frontend). WebSocket TCP 43822, restringido a IPv4 privada y Origin https://krestosa.github.io. No usa TLS en la conexión LAN, pero cada bloque PCM se cifra y autentica con AES-256-GCM; la clave aleatoria de sesión se incluye únicamente en el fragmento del QR y nunca se envía al servidor remoto ni por el socket. El servidor envía un desafío aleatorio por conexión y comprueba prueba de conocimiento de clave antes de admitir audio. Cada secuencia usa un nonce distinto; se rechazan repeticiones, paquetes alterados y clientes adicionales. Se limita tamaño de paquetes, conexiones y tasa. No se graba audio. Usar redes confiables, no compartir el QR. Un atacante activo de LAN puede interrumpir o retransmitir tráfico; no se garantiza autenticidad de mensajes de estado sin cifrar.

Sin certificados locales, APK ni Android SDK. No se alteran firewall, router ni permisos de seguridad. Si Windows bloquea la conexión, autorizar Karaoke.exe en la red de confianza. No abrir puertos a Internet.

PCM mono 48 kHz sin compresión, bloques de 10 ms. AudioWorklet conectado directamente a un Web Worker por MessageChannel: transporte y cifrado fuera de la interfaz. El servidor mantiene colas acotadas, TCP_NODELAY y temporización multimedia de Windows. Se descarta una cola vencida en lugar de aumentar indefinidamente el retardo. Los indicadores muestran RTT de aplicación, profundidad de las colas del receptor y bloques descartados o ausentes (no latencia acústica de extremo a extremo). La latencia real depende del navegador, Wi-Fi y audio de PC; no se midió físicamente. Supresión RNNoise de intensidad ajustable, con medición de señal antes/después del filtro. El modelo de voz puede afectar notas sostenidas.

## Fuente de diseño Windows
Referencia MIT de Microsoft WinUI: https://github.com/microsoft/microsoft-ui-xaml/tree/9b135f0e2fc8a41b73e5603ed082be25c0795a37/controls/dev/CommonStyles
- Button_themeresources.xaml: familias de estados, rellenos y borde de 1 DIP.
- Slider_themeresources.xaml: track de 4 DIP, pulgar y estados de interacción.
- CornerRadius_themeresources.xaml: radios de 4 DIP en controles y 8 DIP en overlays.

Reimplementación Rust en src/fluent.rs. Segoe UI y marco de ventana del sistema; controles renderizados por egui, no widgets XAML reales. El control de supresión adapta el track para mostrar dos niveles a la vez.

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

## Límites de latencia medidos (0.9)

IAudioClient3::GetSharedModeEnginePeriod: entrada y salida predeterminadas a 48 kHz, mínimo compartido 480 frames = 10 ms en ambos dispositivos. No se modificó el modo compartido ni se instaló un driver. Esto impide garantizar 1 ms de extremo a extremo. El modo directo no añade un bloque de retardo DSP; no elimina el período del controlador ni las colas de transporte. AudioWorklet solicita un sink silencioso con latencyHint de 5 ms, con fallback al contexto interactivo. En una prueba física con Brave en Moto G84: 1049 bloques recibidos, 1043 reproducidos y el resto en cola al finalizar, 0 faltantes, 0 tardíos, 0 underruns, 0 descartes de salida, RTT observado 17 ms, separación máxima entre llegadas 45 ms, cola LAN 50 ms y de salida 16 ms. Una variante experimental de captura directa de pista obtuvo 103 ms de separación máxima y 14 descartes; se revirtió. Las métricas de colas y RTT no equivalen a latencia acústica total. Rust/WASM no modificaría los períodos del controlador ni del navegador.

## Umbral real y baja latencia (0.10)

El deslizador principal ahora ajusta un umbral de RMS en dBFS (ventanas de 5 ms, el extremo izquierdo lo desactiva). Cada ventana por debajo del umbral se silencia exactamente; no hay hold que permita que continúe el fondo cuando se cierra. La entrada y salida muestran el mayor RMS de las ventanas procesadas en el último intervalo, antes de la ganancia de escucha; en LAN el mayor RMS entre los micrófonos. La puerta se aplica por micrófono antes de mezclar. El deslizador RNNoise es independiente; su valor inicial es 65% y el umbral inicial es -42 dBFS. No se puede garantizar suprimir voces o ruidos que superen el umbral, y el RNNoise puede afectar canto sostenido. Cuando RNNoise y umbral están desactivados, la ruta DSP es inmediata; el umbral agrega hasta una ventana de 5 ms en la ruta PC directa y el modelo neural conserva su ventana.

El receptor ahora produce audio según la ocupación de la cola consumida por WASAPI; no usa un reloj de reproducción de red independiente. El jitter adaptativo disminuye su objetivo gradualmente al estabilizarse la red y reduce el exceso sostenido. La opción Priorizar baja latencia limita el objetivo a 2–3 bloques de 10 ms y la cola por micrófono a 4 bloques (hasta 3 antes de reproducir), descartando audio atrasado. En pruebas de aproximadamente 11 s con Moto G84: estable, 1110 bloques recibidos, 1 ausente + 1 descartado, sin underruns de salida, RTT 9 ms, cola LAN+salida observada en el móvil 89 ms; baja latencia, 1113 bloques recibidos, 10 ausentes + 23 descartados, sin underruns, RTT 9 ms, cola combinada 39 ms. No son medidas acústicas ni garantías de rendimiento. Para probar baja latencia: añadir fast como cuarto argumento del script phone-smoke.mjs. Para comprobar el umbral de PC: --audio-test-gate. El test --lan-test incluye comprobación de cierre y reapertura por umbral real.
