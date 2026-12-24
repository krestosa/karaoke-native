# Karaoke Native · 0.5

Monitor de micrófonos portátil para Windows 11 x64. Copiar solo Karaoke.exe. Interfaz de escritorio en Rust/egui con diseño visual WinUI 3, Mica nativo DWM y ventana flotante; frontend móvil Material 3 inspirado, sin APK, sin cuentas, sin servicios externos. Los archivos web y RNNoise están embebidos en el ejecutable.

## Uso
1. Abrí Karaoke.exe y conectá auriculares. Activá PC para usar el micrófono de la computadora.
2. Para teléfonos, abrí Wi-Fi y Activar servidor local. PC y móviles deben estar en la misma red privada de confianza.
3. Primera conexión: elegí Certificado · primera vez, descargá karaoke-ca.cer, verificá la huella SHA-256 mostrada en la PC y configurá la confianza de esa CA en el dispositivo. En Android, buscá instalar certificado CA (no certificado Wi-Fi); en iOS, los certificados raíz instalados manualmente requieren confianza SSL explícita en Ajustes > General > Información > Ajustes de confianza de certificados. No ignores advertencias ni confíes en certificados no verificados. El QR del certificado no contiene el secreto de sesión.
4. Volvé a Micrófono, escaneá el QR HTTPS y pulsá Activar micrófono. Autorizá el permiso del navegador. Dejá la página abierta. Al salir, cambiar de página o pulsar detener, el navegador cierra la captura.
5. Hasta cuatro navegadores a la vez, además del micrófono PC. Supresión y volumen comunes; cuando PC y Wi-Fi están activos a la vez, el visualizador corresponde a PC.

El certificado se genera para la IP privada de esta PC. La CA solo firma un certificado de servidor y su clave privada se descarta; la identidad de servidor queda en %LOCALAPPDATA%/KaraokeNative, cifrada con DPAPI del usuario. Es una caché opcional que genera el programa, no una dependencia de distribución. Se mantiene entre arranques para la misma IP, hasta su vencimiento (un año). Si cambia la IP, vence, cambia la cuenta Windows o se pierde la caché, se requiere confiar nuevamente en el certificado. Retirá del dispositivo los certificados de Karaoke que ya no uses. No se modifica la confianza de Windows ni del móvil automáticamente.

Los navegadores exigen un contexto seguro para getUserMedia. La web no puede dar acceso a micrófono mediante HTTP LAN ni instalar certificados de manera silenciosa. No se puede garantizar compatibilidad con todos los navegadores antiguos ni evitar este paso sin un certificado previamente confiable. Documentación: https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia y https://support.apple.com/102390.

## Red y audio

HTTPS/WSS TCP 43822; HTTP TCP 43823 exclusivamente para descargar el certificado público. Se escucha en la IPv4 privada seleccionada por la ruta local. No se usa UPnP, Internet ni servidores externos. Firewall intacto: permitir la aplicación únicamente en redes de confianza si Windows bloquea la conexión. No abrir los puertos al exterior.

La web captura audio mediante getUserMedia/AudioWorklet y envía PCM mono 48 kHz en bloques de 10 ms por WebSocket TLS. No usa WebRTC ni Opus: PCM consume ~768 kbit/s por teléfono, más cabeceras, y evita el coste de un códec; TCP puede introducir retardo ante pérdidas. Se limita el buffer, la tasa, el tamaño de mensajes y los clientes. El servidor exige la clave aleatoria del QR y el Origin exacto. La clave viaja en el fragmento del QR y primer mensaje cifrado. No se guarda audio. Los medidores son niveles RMS antes/después de RNNoise. La supresión máxima puede afectar notas cantadas; no es cancelación de eco. No se midió latencia física.

## Compilación y comprobaciones

- cargo fmt --check
- cargo test --release --locked -- --nocapture
- cargo build --release --locked
- target/release/karaoke-native.exe --audio-test
- target/release/karaoke-native.exe --lan-test
- target/release/karaoke-native.exe --lan-address-test
- node tests/browser-smoke.mjs target/release/karaoke-native.exe <ruta de Chromium>

El test de navegador abre un perfil temporal independiente, usa audio sintético y verifica la identidad TLS contra la CA local; acepta únicamente el SPKI de ese certificado en ese perfil de prueba. No cambia las protecciones del navegador habitual. Prueba HTTPS, permiso de micrófono, AudioWorklet, WSS, recepción PCM y desconexión. No sustituye una prueba en Android/iOS físico. La prueba de cuatro emisores usa clientes WSS sintéticos y salida silenciada.
