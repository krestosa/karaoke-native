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

## Séptima pasada — continuidad de audio LAN y límites de autorización (0.30.5)

Base 5b70054e1db5df8db8eff8559da12684b97eb64e. Sin nuevas dependencias, cambios de formato PCM, retransmisiones TCP de audio ni ampliación de la reserva de reproducción.

- UDP: ventana antirrepetición de 64 datagramas; acepta paquetes fuera de orden una sola vez, tras validar AES-GCM. Los paquetes demasiado antiguos, repetidos o con autenticación incorrecta no se admiten. La ventana es de seguimiento de secuencias, no de almacenamiento de audio.
- Jitter: admite reordenamiento inicial acotado; separa recorte de cola de discontinuidad por pérdida, evitando adelantar la secuencia al siguiente paquete después de una pérdida. Mantiene el reloj de reproducción durante faltantes breves sin reiniciar toda la reserva. Si el sucesor ya está disponible, interpola hasta tres bloques de 1 ms; en ausencia de datos, atenúa hacia silencio. No añade espera artificial ni recupera el contenido original de paquetes perdidos. Se conservan FAST_MIN=6, FAST_MAX=20 y límite de cola rápida de 40 bloques.
- Ensayo determinista de 4000 datagramas de 3 ms con variación alternada de 0/4 ms y reordenamiento: cero faltantes de reproducción y cero recortes en el intervalo medido de casi 12 s; cola observada acotada a 12 bloques de 1 ms. Prueba de pérdida completa de 3 ms con sucesor disponible: tres bloques interpolados, sin salto de secuencia ni nuevo prebuffer; señal constante de prueba sin caída a silencio. Un primer ensayo descubrió el salto por discontinuidad y fue corregido antes de aprobar. UDP real por loopback verifica reordenamiento y rechazo de duplicados, no salida WASAPI física.
- Seguridad: ocho intentos por segundo de autenticación con identidad no vacía (después de autenticar AES y comprobar capacidad); limita el coste de verificación pública en el receptor. El mezclador ofrece bloqueo de identidad firmada hasta reiniciar Wi-Fi, invalida esa identidad en receptor y mezclador, rechaza su nuevo emparejamiento durante la sesión. No se altera el perfil guardado. No es una lista de autorización persistente ni impide que un poseedor del QR se presente con otra clave o cliente anterior sin firma; permanece la autorización por QR compartido. Audio ya en cola puede terminar de reproducirse.
- HTTP: plazo total de escritura de respuesta de 3 s, con prueba de vencimiento que no escribe datos; Android limita el plazo de lectura de respuesta de metadatos a 3 s además de los timeouts individuales. Conexión TCP tiene su propio plazo. No se interponen estos límites en UDP.
- Validación final: 55 pruebas Rust (28+27), Clippy estricto, fmt, regresiones Python de perfiles y concurrencia, firma APK v2/v3, compilación Release Windows. Microbenchmark interno anterior de descifrado/cola/mezcla: mediana 313 ns por datagrama de 3 ms en ambos bancos; no incluye red física, captura, WASAPI ni todos los costes de autenticación/recepción. No es medición de latencia total.
- APK 0.30.5 versionCode 35 SHA-256 59B77B3A095D726604276BCF202DEEE983054D775E87DD84C4E80414050FAA34; EXE SHA-256 38F413B42B090203ADFECBE24A303A03E522CB9E78911E13E110E673D59E71AB. Windows Audio está en ejecución pero no enumeró endpoints presentes; no se certifica reproducción física sin cortes, latencia acústica ni captura con pantalla bloqueada. Se conserva la Release estable y los binarios locales anteriores; esta compilación es candidata.

## Octava pasada — estrés sintético de continuidad LAN

Base c11b362. Se agregan únicamente bancos de prueba bajo cfg(test) en src/lan_synthetic_tests.rs; la ruta de producción y los binarios publicados no cambian.

Ejecutar con la APK candidata 0.30.5 incorporada:
`cargo test --release --locked --offline --lib synthetic_tests -- --ignored --nocapture --test-threads=1`.

### Reloj virtual determinista

Ocho escenarios de 60 s cada uno (480 s virtuales, 26 minutos-fuente), PCM sintético no estacionario, paquetes de 144 muestras / 3 ms y bloques de 48 muestras / 1 ms. Se ejecuta Peer real y se modela la cadencia de producción/consumo con render_reserve real. Se descartan 500 ms iniciales y finales de las métricas por fuente. No se abre micrófono ni salida física.

| Escenario | Fuentes | Cuanto salida (ms) | Bloques válidos | Faltantes | Rebuffer | Silencios | Tardíos | Recortados | Cola jitter máx. (ms) | Racha faltante máx. (ms) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Limpio | 1 | 3 | 59001 | 0 | 0 | 0 | 0 | 0 | 6 | 0 |
| Jitter 0–4 ms | 1 | 3 | 59001 | 0 | 0 | 0 | 0 | 0 | 9 | 0 |
| Jitter 0–4 ms | 4 | 3 | 236004 | 0 | 0 | 0 | 0 | 0 | 9 | 0 |
| Jitter 0–4 ms, salida compartida | 4 | 10 | 236000 | 0 | 0 | 0 | 0 | 0 | 23 | 0 |
| Deriva ±200 ppm + jitter | 4 | 3 | 235965 | 9 | 30 | 36 | 9 | 6 | 21 | 15 |
| Pérdida aislada (1 datagrama cada 500) | 4 | 3 | 235536 | 456 | 12 | 16 | 0 | 0 | 15 | 9 |
| Pérdida consecutiva (2 cada 500) | 4 | 3 | 235047 | 912 | 45 | 349 | 0 | 0 | 18 | 15 |
| Pausa periódica 25 ms + ráfaga | 4 | 3 | 235509 | 228 | 267 | 419 | 228 | 201 | 27 | 21 |

Faltantes = tick de ocultamiento; rebuffer = tick sin reproducción de la fuente; silencios = bloques de fuente prácticamente nulos, no silencios necesariamente de la mezcla. Racha = faltantes más rebuffer consecutivos por fuente. Los contadores son por fuente agregados, excepto máximos. Todos los casos: cero underruns del modelo de render, cola de salida 4 ms (cuanto 3 ms) u 11 ms (cuanto 10 ms). Los cuatro casos sin pérdida/deriva exigen cero faltantes, rebuffer, silencios, tardíos y recortes. Los casos adversos conservan los límites de cola y son diagnósticos, no se declaran libres de cortes.

### UDP y mezclador reales

Dos ejecuciones independientes de ocho segundos en Windows: cuatro clientes UDP cifrados AES-GCM, handshake real, paquetes de 3 ms con variación alternada de 0/4 ms y reordenamiento, receptor native_udp real, network real, DSP y ring buffer real, consumidor virtual de 144 muestras cada 3 ms. Puerto loopback efímero; no se expone LAN ni se abre dispositivo físico. Ventana de contadores de 6999 ms, cada ejecución: 27984 bloques recibidos, 27996 reproducidos, 0 faltantes, 0 tardíos, 0 muestras de underrun, 0 callbacks silenciosos, 0 descartes de salida, máximo 192 muestras (4 ms) en cola, 4 fuentes activas. La diferencia entre recibidos y reproducidos corresponde a los límites temporales de los contadores y datos en cola, no es una medida de pérdidas. Resultados idénticos en ambas ejecuciones. El banco exige operación y colas acotadas; la planificación real del host puede variar, por eso los contadores de diagnóstico se publican.

Se ensayó una variante que retenía hasta dos bloques extra ante cola vacía. En pausa de 25 ms redujo silencios 419→339, pero elevó recortes 201→294; se descartó íntegramente. No se incrementó la reserva ni se aceptó una regresión de latencia para ocultar cortes.

Validación: 55 pruebas de regresión Rust aprobadas (28+27), dos bancos sintéticos aprobados y repetidos, fmt y Clippy estricto aprobados. No se necesitó acceso al teléfono, aceptar diálogos ni mover el mouse. No se mide latencia acústica ni jitter de Wi-Fi físico; 4 ms de cola de salida no equivalen a latencia total de 4 ms. No se garantiza ausencia de cortes con pérdidas reales, deriva prolongada ni interrupciones de radio.
## 0.30.6 — control de volumen por micrófono

- Volumen independiente de sensibilidad, 0–100%, para micrófono PC y fuentes LAN. Valor anterior predeterminado 100%; perfiles identificados guardan ambos controles con el mismo mecanismo diferido y atómico. La fuente local usa producto de sensibilidad y volumen con suavizado existente. LAN suaviza volumen durante un bloque de 1 ms sin ampliar colas ni cambiar protocolo.
- 55 pruebas Rust, Clippy, dos bancos sintéticos, persistencia y concurrencia aprobados. Prueba LAN: 27.996 bloques reproducidos, cero faltantes, descartes, underruns o callbacks silenciosos antes del mute; cola de salida 4 ms. Mute de todas las fuentes verificó 140 callbacks de PCM cero sin underruns. El banco también cambia una sola fuente durante la ventana de continuidad.
- EXE SHA-256 B2D1B1C611C53B60A999336C56028376398315D0F699481AC73A1530744C0EE1. APK 0.30.5 incorporada sin cambios. No se certifica hardware acústico o Wi-Fi físico en esta pasada.