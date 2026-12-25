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

## Cuarta pasada — persistencia concurrente y Android remoto

- APK 0.30.1 instalada por Android MCP en Moto G84: hash exacto B49DBAEB944C429653D922F1522C5B41922487EC9388846E43CAE70021C5831E, firma conservada, permisos previos conservados y apertura/controles principales verificados. Se eliminaron los archivos temporales de transferencia. No se verificó captura física contra Windows: teléfono fuera de la LAN doméstica. El ensayo adicional de instrumentación no se ejecutó por bloqueo de seguridad de herramienta; no se intentó sortearlo. La acción UI posterior no se ejecutó porque la app ya no estaba en primer plano.
- Sensibilidad: aplicación inmediata en memoria, guardado diferido 350 ms después del último cambio, I/O en worker sin puntero al motor y flush al cierre. El caché conserva cambios concurrentes mientras se escribe. Prueba real: 100 cambios sin archivo hasta flush; recuperación tras reinicio.
- Persistencia multiproceso: bloqueo de archivo separado y fusión con el JSON más reciente antes de reemplazo atómico. Dos procesos concurrentes preservaron alias y ganancia. Prueba de perfiles corruptos sigue pasando.
- WinUI instancia única por usuario/sesión: segunda instancia termina, primera permanece operativa; SINGLE_INSTANCE=PASS en EXE final. No se modificó el formato de configuración ni el protocolo LAN.
- 38 pruebas Rust, Clippy y compilación Windows aprobados. EXE candidato SHA-256 327AA2DE948A894AC1232DBE7C2B78EEDB89C0D1DD4050BFE3F91D39DE13910B. No se sustituye RC1 ni se certifica audio físico Windows. Pendientes: reconexión ante cambio de IP/red, identidad individual criptográfica, captura bloqueada/acople/latencia acústica; no exponer la LAN por Internet.

## Quinta pasada — recuperación de red e identidad individual (0.30.3)

- Android: tres intentos como máximo después de una sesión con ACK autenticado reciente; la política de admisión de intentos usa una ventana de 20 s desde el último ACK. Un intento iniciado puede terminar después de esa ventana. Cierra socket, captura, ACK worker y efectos antes de reintentar. No reconecta tras detención explícita ni cambia de destino. Estados de reconexión en UI y notificación.
- Windows: NetworkAddressChanged con debounce de 750 ms; misma IP no reinicia sesión. Si cambia o desaparece la IP privada preferida, elimina servidor y QR anterior. Si hay nueva IP, arranca LAN con nueva clave y pide otro QR; si no, informa detención. No busca servidores en redes ajenas ni abre puertos a Internet.
- Identidad individual: ECDSA P-256/SHA-256 mediante Android Keystore; prueba ligada al hash de clave QR, hello, challenge, UUID y modelo. Generación de clave anterior al hello. Windows identifica perfiles por hash de la clave pública, verifica firma solo en autenticación, y reconoce reintentos exactos sin repetir verificación. Java/Rust y UDP firmado probados. Clientes antiguos siguen admitidos con identidad sin firma; no se migra automáticamente el alias o la sensibilidad UUID a la nueva identidad porque el UUID no prueba posesión. No se elimina el perfil anterior. La autorización y el cifrado de audio todavía dependen de la clave compartida del QR: la firma no implica exclusión de otros poseedores de esa clave ni autenticación individual de cada datagrama.
- Seguridad: la primera dependencia p256 0.13.2 introdujo crypto-bigint 0.5.5 con RUSTSEC-2026-0387. Migrada a p256 0.14.0 / crypto-bigint 0.7.12; consulta OSV final de 192 paquetes (incluido ZXing) sin avisos devueltos. No se añadió excepción de auditoría.
- Pruebas finales: 43 Rust aprobadas (22+21), Clippy, fmt, Java ReconnectPolicyTest y DeviceProofTest, vector Java verificado por Rust, autenticación UDP firmada, recuperación de perfiles corruptos y fusión concurrente. Microbenchmark 310–322 ns por paquete de 3 ms; no es latencia acústica. APK firmada v2/v3 y EXE publicados localmente.
- APK 0.30.3 (versionCode 33) instalada mediante Android MCP en Moto G84; SHA-256 94C5ABCDA0BDB5B8E9026B9377A8F1EC9BC9CB27FFE2A52A7D6433DEE1734746, firma v3 y permisos anteriores comprobados. Temporales de transferencia eliminados. No se abrió la app para no interrumpir el uso actual del teléfono.
- EXE candidato SHA-256 E51CDB83203C01274700E87B462072A90C9B9C28F5F26B62D2A22825F47A440E. No se sustituyó el EXE raíz ni RC1; permanecen pendientes cambio de IP real, reconexión física, Keystore real contra Windows, pantalla bloqueada, pruebas de acople y latencia acústica. El teléfono está fuera de la LAN y Windows no enumeró endpoints de audio en la inspección. Las pruebas de política y de protocolo no certifican hardware.

## Sexta pasada — confirmaciones vencidas, cierre de captura y protección de perfiles (0.30.4)

Base 6e14a1da5685d642ede09480313c1d0d58c1f35e. Sin cambios de protocolo, formatos PCM ni dependencias.

- ACK UDP: ventana circular acotada a 256 secuencias, con marca temporal exacta y verificación de antigüedad máxima de 2 s. Un ACK autenticado correspondiente a una entrada sobrescrita, vencida, de otra sesión o posterior a la detención no actualiza RTT ni liveness. Reinicio de ventana entre intentos, cierre del socket y verificación de terminación del hilo receptor antes de reintentar. ACK_WINDOW_STALE_OVERWRITE_RESET=PASS.
- Recursos Android: la liberación del Wi-Fi lock, efecto AGC y AudioRecord se intenta independientemente; los fallos se registran. El inicio del hilo queda dentro del manejo de errores. La detención normal mantiene la guarda del servicio y estado Deteniendo hasta que el trabajador finaliza su limpieza, evitando un reinicio normal superpuesto; se actualiza la notificación. Destrucción externa del servicio realiza limpieza forzada. No se certifican bloqueos de HAL ni comportamiento de OEM mediante este cambio.
- Perfiles: lectura estricta antes de escribir bajo el bloqueo existente. Solo archivo inexistente se interpreta como configuración nueva. Error de I/O, JSON raíz inválido o límite de 1 MiB impiden reemplazar el archivo; se conserva la recuperación selectiva de entradas no objeto de un JSON válido. El arranque todavía puede usar valores predeterminados si falla la lectura; el guardado devuelve error. Prueba real con JSON truncado, raíz array y archivo sobredimensionado: bytes originales intactos, sin temporales. UNREADABLE_PROFILE_NOT_OVERWRITTEN=PASS. Pruebas de recuperación parcial, persistencia diferida y concurrencia continúan aprobadas.
- Regresión: 43 pruebas Rust (22+21), Clippy estricto, build Release, tres bancos Java (ACK, política de reconexión, firma individual), recuperación y concurrencia Python aprobados. APK 0.30.4 (versionCode 34) con firma v2/v3 verificada; EXE candidato compilado.
- APK SHA-256 252BB431DDB2D3A73492D3B88CDCA366DFD1A7CBED94742F309A5435159167CC; EXE SHA-256 0EEED6B965AEC25AA16D57E64521B91FAF9CAEE7621A72085D57A2F0164A7348. No se sustituyeron el EXE principal, la Release RC1 ni la APK instalada 0.30.3. No hay verificación física de los nuevos flujos de cierre/reconexión ni de latencia acústica: Windows no enumeró endpoints y el teléfono sigue fuera de la LAN. Pendientes de diseño: limitar coste de autenticación por sesión en receptor UDP, plazo total de respuestas multimedia TCP, autorización individual revocable y prueba física. No se afirma auditoría exhaustiva ni ausencia absoluta de vulnerabilidades.