# Auditoría técnica — candidata 0.30

Fecha: 2026-12-24. Base publicada: v0.29, b5060b1567eaefc70596a5fce9c0c26b013c4b09.
Rama: audit/0.30. No se modifica la Release publicada.

## Hallazgos y correcciones

| Área | Hallazgo | Estado |
| --- | --- | --- |
| Media LAN | Se enviaba JSON y carátula completa cada 2 s incluso sin cambios. | Corregido: SHA-256 del contenido incluido en el HMAC de la solicitud condicional; respuesta AES-GCM vacía autenticada de 28 bytes si coincide. Compatible con clientes antiguos y fallback hacia servidores antiguos. |
| Perfiles | Mutex de lectura retenido durante I/O de persistencia; snapshot retenía además el registro del mezclador mientras resolvía perfiles. | Corregido: serialización de escritores separada y snapshot de referencias antes de resolver nombres. |
| Dispositivos | Refrescar enumeración restablecía ambos selectores a predeterminado. | Corregido; test local de dos procesos con selección explícita. |
| Mezclador | Reconstrucción de todas las tarjetas al cambiar la lista de entradas, con pérdida potencial de foco/edición. | Corregido: diff por ID/identidad, conservación de tarjetas existentes. |
| QR | Altura fija podía recortar acciones en ciertas configuraciones. | Corregido: ventana independiente de 380 x 485 DIP y contenedor desplazable. |
| Android | Estado listo antes de confirmar acceso; escanear QR durante captura detenía el micrófono incluso al cancelar. | Corregido: comprobación autenticada de disponibilidad, aviso de desconexión y guardas antes de reemparejar. |
| Android | Denegación de permiso sin explicación y riesgo de reinicio durante transición de Activity/servicio. | Corregido: mensaje explícito y estado pendiente hasta confirmación/fallo. |
| Pruebas | Banco de perfiles dependía del modelo g84 y no cubría refresco; pruebas de media no cambiaban pista. | Mejorado: modelo dinámico, directorio aislado configurable, modo local, cambio de pista y banco UI Windows. |

## Evidencia de ejecución

- Base: 30 pruebas Rust aprobadas (dos ejecutables), Clippy y fmt.
- Candidata final: 32 pruebas Rust aprobadas, 2 benchmarks ejecutados aparte (309 ns mediana de ruta interna de paquete de 3 ms en ambos bancos), Clippy estricto, APK firmada v2/v3 y publish Release.
- UI Android física: instrumentación PASS, resultado -1, 1080 x 2400; controles accesibles, toggle de métricas y guarda de emparejamiento.
- Perfiles locales: DEVICE_REFRESH_PRESERVES_SELECTION y USB_PROFILE_AFTER_PROCESS_RESTART PASS, en dos procesos y directorio aislado.
- Windows final: QR_WINDOW_AND_EMBEDDED_APK, QR_CLOSE_KEEPS_LAN_STOP_RELEASES_PORTS, SETTINGS_AND_MIXER PASS; comparación SHA-256 de APK incorporada. Ventana principal sin cambio de dimensiones y acciones dentro del popup.
- Reconexión física/metadata cambiante y captura bloqueada: no concluidas en 0.30; el Motorola pasó a Dozing/keyguard durante el ensayo, sin crash observado. No se elude el bloqueo.
- NuGet: listado de dependencias vulnerables transitivas sin resultados en el origen consultado.
- OSV: 162 paquetes de registro consultados del Cargo.lock; un aviso: ringbuf 0.3.3, RUSTSEC-2026-0293 (https://rustsec.org/advisories/RUSTSEC-2026-0293.html). Requiere 0.5.2 o posterior. La condición reportada es Drop que entra en pánico durante skip/clear; los buffers revisados contienen exclusivamente f32. No se afirma que la dependencia esté libre de vulnerabilidades. Se conserva temporalmente por el impacto de migrar la ruta de tiempo real sin prueba física.

## Límites y siguientes prioridades

- No se certificó latencia acústica extremo a extremo, supresión acústica de acople ni Samsung. El detector heurístico puede atenuar notas vocales sostenidas.
- La selección de interfaz LAN sigue la ruta preferida de Windows; VPN/múltiples NIC y cambios de IP requieren pruebas específicas.
- La persistencia de ganancia todavía puede escribir por movimiento de slider en el dispatcher; se eliminó la espera de I/O bajo el mutex de lecturas, no se introdujo un escritor asíncrono ni debounce sin validar cierre/desconexión.
- Firma Android sigue siendo la clave de desarrollo existente para mantener actualizaciones; una distribución amplia requiere una estrategia de firma de producción. La distribución HTTP local requiere LAN confiable; audio y metadatos autenticados/cifrados. No hay identidad individual criptográfica más allá de la clave compartida de sesión.
- Cliente web y diagnósticos antiguos no son el flujo publicado; no se reejecutaron todos sus bancos. No es una auditoría formal exhaustiva de todas las dependencias y dispositivos.
- No publicar v0.30 como Release estable hasta reproducir las pruebas físicas pendientes. La publicación candidata se mantiene separada de v0.29.

## Segunda pasada — corrección de dependencia y regresión de audio

- Migración de ringbuf 0.3.3 a 0.5.2, conservando capacidades y formato de los buffers. Consulta OSV de 164 paquetes Rust y ZXing 3.5.3: 0 avisos devueltos (no equivale a ausencia absoluta de vulnerabilidades).
- La primera ejecución del navegador reveló descartes de salida: el mezclador solicitaba una reserva mayor que el límite de recorte WASAPI. Se unificó la fórmula de reserva y se acotó el excedente a un bloque de 1 ms. Nueva prueba de límites.
- Final: 34 pruebas Rust aprobadas, Clippy estricto. Java: remuestreo 44.1 kHz (1.44M muestras), PCM negativo, enlaces privados y QR rotados/invertidos aprobados.
- WASAPI USB real, antes de la corrección específica de salida LAN: 3 ms captura exclusiva, período compartido de salida 10 ms, sin descartes ni underruns en régimen estable. Siete verificaciones de configuración simultánea, cambios de entrada/salida, cierre de puertos y nuevas sesiones aprobadas.
- Cuatro emisores WebSocket: 4800 bloques recibidos en cada modo, cero descartes de salida, cero underruns y errores; modo normal 4760 reproducidos/0 faltantes, rápido 4800 reproducidos/6 faltantes. Navegador Brave con captura sintética: 815 recibidos, 800 reproducidos, 0 faltantes/tardíos/underruns/descartes. Se verificó desconexión.
- Emisor sintético del protocolo Android (1000 datagramas de 3 ms): 3000 bloques recibidos, 2994 reproducidos, 126 faltantes de playout, 0 tardíos, 0 underruns, 0 descartes, 0 errores; autenticación de identidad y ACK verificados. No es prueba física Android ni certifica continuidad acústica.
- EXE final: QR independiente, APK embebida exacta, cerrar QR conserva LAN, detener libera TCP/UDP, configuración y mezclador aprobados.
- Motorola: continúa bloqueado por keyguard; no se elude el bloqueo. No se afirma validación física de captura/reconexión 0.30 ni supresión acústica o latencia total. v0.30-rc.1 es candidata, v0.29 permanece estable.

## Tercera pasada — recuperación, autenticación y estados (candidata local posterior a RC1)

Base dceaf8bb717594753befbcf2ddbc3f94dc1163da. Sin cambios de protocolo ni dependencias.

- UDP: las retransmisiones de autenticación conservan su ACK, pero no renuevan la sesión; los paquetes sobre el presupuesto tampoco renuevan actividad. Un nuevo hello puede sustituir únicamente un emparejamiento pendiente en el mismo endpoint; no puede desalojar una sesión activa. Android permite reintentos de hello durante 2.8 s para cubrir la expiración de 2 s y descarta ACK con etiqueta inválida.
- Mezclador: separa última llegada autenticada de la última muestra aceptada, sin modificar secuencia ni reproducir paquetes tardíos. Expira entradas antes de admitir otras. Pruebas de replay/vencimiento, cambio de challenge y liveness tardío aprobadas.
- Perfiles: lectura acotada a 1 MiB, descarta entradas no objeto o claves inválidas; preserva las válidas. Entrada/salida se escriben juntas por rename, temporales por proceso. Si el dispositivo cambia pero no se guarda, el error lo indica. Prueba real con archivo corrupto aislado y dos procesos: PROFILE_WRITE, PROFILE_READ y MALFORMED_PROFILE_RECOVERY_ATOMIC_SELECTION PASS, sin audio conectado.
- Android: conserva arranque pendiente y estado explícito en recreación de Activity, evita inicios duplicados durante servicio activo, consume URI recibida una sola vez, limpia observador únicamente si sigue siendo el propio. La disponibilidad de PC se muestra en línea separada sin borrar el error o detención; fallo de JSON cuenta como fallo de metadatos. APK 0.30.1 (versionCode 31) compilada y firma v2/v3 verificada.
- 38 pruebas Rust aprobadas (19 en cada banco), Clippy estricto y publicación Windows completada. EXE candidato SHA-256 EEC305DB05025028248B70C743CD445BF96F5EB800AD74A14AA3FF084579B22E; APK SHA-256 B49DBAEB944C429653D922F1522C5B41922487EC9388846E43CAE70021C5831E.
- Bloqueo: los servicios Windows Audio están en ejecución, pero la enumeración de entradas/salidas WASAPI devolvió listas vacías y ADB no detectó dispositivos. No se pudo realizar regresión física UDP/WASAPI, UI Android ni el banco de flujos Windows con LAN. No se declara certificación de la candidata ni se sustituye la Release previa.
- Pendientes: sincronización de perfiles entre múltiples procesos de Karaoke (los temporales separados evitan colisión de nombre, no pérdida de actualizaciones), identidad individual fuerte en vez de clave de sesión compartida, manejo de cambio de interfaz/red, escritura de slider fuera del dispatcher y prueba acústica. No se amplía el alcance de esta pasada con cambios no verificados.
