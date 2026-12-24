# Karaoke Native 0.7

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

PCM mono 48 kHz, bloques de 10 ms y buffer de jitter, sin WebRTC/Opus. La latencia real depende del navegador, Wi-Fi y audio de PC; no se midió físicamente. Supresión RNNoise de intensidad ajustable, con medición de señal antes/después del filtro. El modelo de voz puede afectar notas sostenidas.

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
target/release/karaoke-native.exe --lan-test
node tests/browser-smoke.mjs target/release/karaoke-native.exe <ruta Chromium>

El test del navegador visita GitHub Pages realmente, concede permisos ordinarios en un perfil aislado, usa audio sintético y verifica recepción de PCM en Rust y cierre. No ignora errores de certificado. Pruebas de cuatro clientes sintéticos, clave incorrecta, quinto cliente rechazado, manipulación de paquetes y cierre. El audio de prueba va a salida silenciada. No se probó aún Android/iOS físico ni latencia real.
