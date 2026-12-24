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
- No publicar automáticamente v0.30 como Release estable hasta reproducir las pruebas físicas pendientes.
