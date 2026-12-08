# Auditoría de rendimiento — pasada 3 (diciembre 2026)

Fecha: 2026-12-07. Rama `perf/pass-3`, base `main` en `cd662a9`; árbol de trabajo sin confirmar. Apple M1 de 8 GB, Bun 1.4.5, cargo 1.95, build release. Continúa `docs/perf-audit-2026-12.md`. Regla del usuario: lo que se muestra no cambia y nada se rompe; todas las comparaciones de píxeles son byte a byte.

> **Corrección (2026-12-08): qué miden las cifras de `direct`.** Todas las cifras `direct` de este documento y de `docs/perf-audit-2026-12.md` son **tiempos del lado del productor con stdout a `/dev/null`**: no incluyen la transferencia por el pty ni la decodificación base64 + inflate del terminal. `shm` se medía contra un consumidor que lee y copia cada segmento, así que las comparaciones `direct` frente a `shm` (incluido lo que aquí sugiere que `direct` iguala o supera a `shm`) no eran entre iguales y **no representan lo que ve el usuario**. Medido de extremo a extremo en Ghostty 1.4.0 (sección 6), `shm` es más rápido en todas las escenas: ~1.6–2x con cambios pequeños y ~2–3x con cambios de frame completo; `direct` sigue siendo la única opción por SSH y tmux. Las mejoras relativas antes/después de `direct` abajo siguen siendo válidas como **costo de CPU del motor en el productor**. El arnés ya corre `direct` detrás de un consumidor y reporta `e2eMs` (ver sección 6 y 7.12 de `docs/perf-audit-2026-12.md`).

## Resumen

| Métrica | `main` | Ahora |
|---|---|---|
| Frame `direct` 1080p, promedio de `totalMs`, **solo productor** (7.11) | dirty-region 3.43, compositor-only 3.05, hover-transition 3.45, scroll-heavy ~4.9, animated ~6.7, long-list-color ~6.1, long-list-height 19–21 (8.33 tras 7.11), text-heavy ~6.7 ms | 2.2, 1.8, 2.1, 2.9, 3.2, 2.9, 3.9, 2.6 ms |
| Frame `shm` 1080p, `totalMs` del productor con consumidor (7.3, `HEAD`) | dashboard-1080p 4.00, dirty-region 3.52, compositor-only 2.71, hover-transition 3.65, scroll-heavy 4.51 ms | 2.7 (omitido por idéntico), 2.7, 2.2, 3.0, 3.7 ms |
| Arranque en caliente (primer frame desde el spawn, caché JSX caliente) | app pequeña 640–700 ms; showcase ~680 ms | **143 ms**; **214 ms** |
| Arranque con caché JSX fría (primera vez) | no aplica (sin caché) | 600 ms y 705–722 ms (sin caché: 570 y 667 ms; sobrecoste de huella y escritura ≈ 30–55 ms) |
| CPU en reposo con el mouse moviéndose sobre contenido estático (showcase, 60 Hz) | 7.2 % (534 frames internos en 30 s) | 2.3 % (app pequeña 1.9 %); 0 frames internos presentados |
| Resize, arrastre de 200 pasos (showcase), `footprint` | 166 → 278–357 MB | 167 → 207 MB (4 s en reposo) |
| Resize, evento → frame (p50 / p99 / máx) | 11.4 / 130 / 294 ms, ~2 frames por evento | 12.0 / 35 / 55 ms, 1 frame por evento; el último frame tiene el tamaño final |

Cifras de `main` tomadas de las secciones 7.3 y 7.11 de `docs/perf-audit-2026-12.md` y de las mediciones "antes" de cada área (sección 2); cifras actuales medidas en la verificación final (sección 3), 3 corridas de 300 frames con 60 de calentamiento. Ninguna escena es más lenta que `main` (en CPU de productor; ver la corrección: no se midió el original de extremo a extremo).

## 1. Hallazgos de la auditoría

1. **Arranque dominado por Babel (MEDIDO).** El JSX se transforma con Babel en cuatro sitios, sin caché: ≈ 400 ms por arranque desde el código fuente (≈ 100 ms de carga e inicialización de Babel y ≈ 300 ms de transformaciones repetidas de archivos sin cambios).
2. **Arranque con la caché de shaders de Metal fría (MEDIDO).** Los 21 pipelines se creaban al iniciar: ~1.5 s en frío (primer frame a 1.6–2.5 s), ~10 ms en caliente.
3. **Memoria tras un redimensionado (MEDIDO).** Las texturas de targets superados volvían al pool por tamaño y, como el TTL del pool solo avanza al presentar, no se liberaban en reposo: +110 a +190 MB tras un arrastre.
4. **Movimiento del puntero (MEDIDO).** Cada movimiento con algún nodo reactivo despertaba un frame completo aunque no cambiara nada (7.2 % de CPU con el mouse quieto sobre contenido estático), y `hasPointerReactiveNodes` recorría todo el árbol.
5. **Resize (MEDIDO).** Cada evento corría `frame()` síncrono, dos frames por evento (uno con el viewport nuevo y contenido viejo).
6. **Transporte `direct` (MEDIDO en prototipo).** La lectura de la GPU pasaba por un buffer intermedio (1.0 ms a 1080p, 3.75 ms a 4K), zlib corría en serie (8.9 ms en frío a 1080p), el frame se hasheaba dos veces y cada frame pasaba por `from_utf8_lossy` y `format!`.
7. **Recorrido del motor (LEÍDO y MEDIDO).** La retención de hijos recortados solo sobrevivía a frames de scroll puro (cambio de altura con 5000 filas: 5.4 ms); `updateLayerStabilityCounters` recorría todo `nodeRefById` en cada frame; había un camino de daño por nodo que escribía en un campo que nadie leía.
8. **Latencia al teclear (diagnóstico).** La cola de 73–297 ms de la auditoría anterior no se reprodujo (p50 14.4 ms, máx ~21 ms).

## 2. Qué se implementó

Cada subsección conserva su propia medición y verificación del momento en que se hizo; la verificación del árbol completo está en la sección 3. Orden: transporte, motor, arranque y memoria, puntero y resize, caché de transformación JSX.

### Transporte: lectura mapeable y zlib por bandas en `direct`

Fecha: 2026-12-07. Apple M1 de 8 GB. Archivos: `native/libvexart/src/kitty/{band_zlib.rs,encoder.rs,direct_transport.rs,frame_cache.rs,transport.rs}`, `composite/{readback.rs,target.rs,copy.rs}`, `paint/context.rs` (solo la petición de feature y el campo `readback_path`), `Cargo.toml` (`adler2 = "2"`, ya estaba en `Cargo.lock` de forma transitiva).

#### Lectura (readback) sin copia

`ReadbackPath { Staged, Mappable }` (en `readback.rs`) se decide una sola vez al crear el dispositivo (`WgpuContext::new`, campo `readback_path`) según `Features::MAPPABLE_PRIMARY_BUFFERS` del adaptador, y esa feature se pide al dispositivo. `Mappable`: el pase `unpremultiply_pack` (shader sin cambios) escribe en un buffer `STORAGE | MAP_READ` que se mapea directamente; no se crean buffers de staging ni se hace `copy_buffer_to_buffer`. `Staged`: el camino de siempre (`STORAGE | COPY_SRC` + dos staging ping-pong). Cada `TargetRecord` guarda la ruta con la que reservó sus buffers (`readback_path`, fija; `debug_assert` si cambia) y `unmap_staging` desmapea el buffer que corresponde a esa ruta. Gancho de prueba: `WgpuContext::force_readback_path` (`#[cfg(test)]`).

Medido en el prototipo de la auditoría: lectura drenada 1.0 → 0.5 ms a 1080p y 3.75 → 1.5 ms a 4K.

#### zlib por bandas, en paralelo y con caché

- El frame se parte en bandas de filas completas (~128 KiB: 32 filas a 1080p, 64 bandas). Cada banda es deflate crudo con `Sync` flush (alineada a byte, sin referencias entre bandas). Flujo: `78 01 | bandas | 03 00 | adler32` (`03 00` = bloque final fijo vacío; adler32 combinado con `adler_combine`). Es un único flujo zlib válido; el terminal decodifica los mismos bytes.
- Pool persistente (`WorkerPool`): hasta 3 hilos `vexart-zlib-N` más el hilo llamador; cada uno con su `Compress` reutilizado. Un lote por frame (`Batch`) reparte bandas con un contador atómico; el llamador espera a que terminen todas antes de devolver (la ventana de píxeles prestada por puntero crudo es válida hasta entonces; el `unsafe` está documentado). Un pánico o error de una banda sale como `Err` y `PixelPayload::encode_banded` cae a `Raw` (representación válida, igual que antes). Ciclo de vida simétrico: se crea perezosamente (uno por hilo de render) y `band_zlib::shutdown()` (llamado desde `cleanup_shm_on_shutdown`) cierra los canales y une los hilos; `Drop` hace lo mismo al salir el hilo.
- Caché por contenido: clave `(xxh3 de la banda, largo)`, valor = deflate de la banda + adler. Dos generaciones (`current`/`previous`) de 8 MiB cada una; la memoria total queda acotada a ~2 x (8 MiB + una banda). Bandas repetidas dentro de un frame se comprimen una sola vez. Una banda sin cambios cuesta solo su hash.
- Un solo escaneo: `BandHashes::scan` calcula los hashes por banda una vez; `payload_hash` (usado por `direct` y por `shm`) ahora es `xxh3_seeded(placement, digest(hashes de bandas))`, así que el frame ya no se hashea dos veces. Equivalencia para dedup: mismo píxel + misma colocación (`width,height,col,row,z`) ⇒ mismo digest; cualquier píxel o campo distinto ⇒ digest distinto (test). Los tests existentes de dedup pasan sin cambios.
- Buffer de escape único: `append_frame_direct` / `append_animation_frame_direct` escriben en un `Vec<u8>` ya con `ESC 7 ESC[r;cH`, el `a=d` si corresponde y `ESC 8`; sin `from_utf8_lossy` ni `format!`. Los bytes escritos al terminal son los mismos que antes salvo el contenido del flujo zlib. `emit_direct_inner` es ahora `emit_direct_rgba_at(.., 0, 0, 0)` (idéntico).
- Estadísticas nativas de `direct` (antes todo en 0): `compress_us`, `write_us` (ya no queda en 0 con la escritura dentro de `encode_us`; `encode_us` sigue abarcando hash+compresión+escritura), `raw_bytes`, `payload_bytes` (zlib antes de base64) y `FLAG_COMPRESSED`. Un frame omitido por idéntico devuelve todo en 0. La guarda de emisión de `scripts/frame-breakdown.tsx` ya está unificada: un frame `direct` con `payloadBytes == 0` cuenta como "omitido por idéntico", igual que en `shm` (ver sección 3). Cuanto escriba `shm` no cambia.

Microbenchmark (frame 1080p con filas de ruido cada 7, 20 iteraciones, release): compresión fría 8.9 ms en serie → 2.6 ms con 3 hilos; frame idéntico 0.3 ms (solo hashes); 40 filas cambiadas 0.5-0.7 ms. Tamaño de banda 32K-512K: mismo tamaño comprimido (±1 %), tiempo frío y parcial mínimo en 64K-128K; se dejó 128 KiB.

#### Verificación

- `cargo test`: 240 pasan (221 originales + los nuevos y los de otros agentes), 0 fallan; `cargo build --release` sin avisos nuevos; `bun run typecheck` limpio; tests TS `kitty|transport|presentation|shm`: 64 pasan.
- Flujo decodificado == entrada (`band_zlib_tests.rs`, con `flate2::ZlibDecoder`, que valida el adler32): formas 1x1, 1 fila, alturas que dejan última banda parcial, banda exacta, filas anchas, ceros, 0xFF, ruido y contenido tipo UI; entradas vacías y de largo no múltiplo de 4; con 0 y con 3 hilos; secuencia de 30 frames con aciertos y fallos intercalados (a lo sumo 1 banda recomprimida por cambio puntual; frame idéntico = flujo idéntico byte a byte); cota de memoria de la caché; `adler_combine` contra el adler de la concatenación; unión de hilos al soltar; `shutdown` idempotente y recreación.
- Lectura: `mappable_and_staged_readback_return_identical_bytes` (6 tamaños, incluidos 1x1, 7x5, 257x129, 1000x3; 3 lecturas por target; este adaptador sí soporta la feature, así que ambas rutas se compararon) y comprobaciones de que `Mappable` no reserva staging.
- Extremo a extremo en Rust (`direct_frame_from_gpu_readback_decodes_to_the_readback_bytes_on_both_paths`): textura → readback (ambas rutas) → `emit_frame` capturado en memoria → base64 + zlib → idéntico a `readback_rgba`; y `direct_stream_decodes_to_the_input_across_hits_misses_and_resizes` (con y sin animación, dedup por colocación, redimensionado).
- Flujo real: `frame-breakdown --transport=direct` bajo un pty, decodificado con `node:zlib` independiente: 535 imágenes, 0 inválidas (zlib y tamaño correctos). (Con un pipe normal la escritura nativa falla con EAGAIN porque el pipe queda no bloqueante; es previo a este cambio.)
- Píxeles: 42 escenas idénticas a las referencias (`verify3/px`), golden del dashboard idéntico (`verify3/gold`).
- Tras el `git stash`/`pop` accidental de otro agente se comprobó que todas las ediciones seguían presentes, se recompiló `cargo build --release` y se repitió `cargo test --lib`, escenas, golden y benchmarks con ese binario.

#### Benchmarks (`frame-breakdown`, 300 frames, 60 de calentamiento, 3 corridas, stdout a /dev/null; `direct` = solo productor, ver la corrección del inicio)

"Antes" = tabla de 7.11 (`direct`, corridas 7-9, `totalMs` promedio); incluye solo cambios de esa tanda, mientras que "ahora" también contiene el trabajo de otros agentes de esta pasada, por lo que no toda la mejora es del transporte. `shm` no usa la ruta de bandas (solo lectura mapeable y el digest).

| Escena | Antes `direct` (productor) | Ahora `direct` (productor, 3 corridas) | Ahora `shm` (con consumidor, 3 corridas) |
|---|---|---|---|
| dashboard-800x600 | 1.25 | 1.37 / 1.25 / 1.47 | 1.17 / 1.21 / 1.20 (omitido) |
| dashboard-1080p | 2.86 | 2.73 / 2.69 / 2.62 | 2.59 / 2.60 / 2.66 (omitido) |
| dirty-region | 3.37 | 1.79 / 2.05 / 2.09 | 2.55 / 2.52 / 2.58 |
| compositor-only | 3.09 | 1.50 / 1.51 / 2.07 | 2.17 / 2.11 / 2.11 |
| hover-transition | 3.50 | 1.89 / 2.01 / 2.07 | 2.69 / 2.64 / 2.65 |
| scroll-heavy | 4.65 | 2.82 / 3.00 / 2.85 | 3.51 / 3.54 / 3.54 |
| dashboard-1080p-animated | 6.64 | 3.25 / 3.34 / 3.12 | 3.58 / 3.56 / 3.62 |
| long-list-5000-color | 5.42 | 3.12 / 3.01 / 2.81 | 3.35 / 3.51 / 3.39 |
| long-list-5000-height | 8.33 | 4.61 / 4.03 / 3.74 | 4.42 / 4.41 / 4.55 |
| text-heavy-40 | 6.62 | 2.71 / 2.58 / 2.54 | 2.98 / 3.05 / 3.04 |

Todas las corridas con código 0; `direct` emite 300/300 salvo `noop-retained` (0, esperado) según la guarda de entonces, que contaba todo frame `direct` como emitido (con la guarda unificada de la sección 3 las dos escenas estáticas figuran como omitidas); `shm` emite 0 en las dos escenas estáticas (omitidas por idéntico) y 300/300 en el resto. Los presupuestos de `scripts/frame-breakdown-budgets.json` (piso `min`) quedan holgados con estas cifras; regenerados en la verificación final (sección 3).

### Motor: recorrido incremental

Fecha: 2026-12-07. Archivos: `loop/composite.ts`, `loop/pipeline-traverse.ts`, `loop/paint-layer.ts`, `loop/pipeline-damage.ts`, `loop/pipeline-types.ts`, `loop/composite-schedule.ts` y Flexily (`layout-zero.ts`, `node-zero.ts`, `node-zero-tree.ts`, `types/node-zero.d.ts`).

#### 1. Hijos fuera de pantalla retenidos también con cambios de layout (hecho)

Hasta ahora la retención de hijos recortados de un contenedor con scroll solo sobrevivía a frames de scroll puro; cualquier cambio de layout subía la época y obligaba a recorrer los N hijos. Ahora un frame cuya única novedad es el layout (mismas condiciones de `mutationSeq`, tema, viewport y `pendingInvalidate`, sin `forceLayerRepaint`) conserva la época y la travesía revalida cada hijo retenido contra Flexily.

- **Sello de pase en Flexily.** `Node._calcGen` (lectura `getCalcGen()`) recibe el id del pase de `computeLayout` en `layoutNode`, tanto tras el fallo de huella como en la salida `display:none`; ni un golpe de huella ni el desplazamiento rígido de un hermano (pase incremental por hijo sucio) lo tocan. El contador es estrictamente creciente, también con pases reentrantes. Documentado en `UPSTREAM.md` y `src/CLAUDE.md`.
- **Invariante** (comentario "Retained children under a layout change" en `pipeline-traverse.ts`): mismo sello que al registrar = no se recalculó = su subárbol es idéntico en relativo a él; solo puede cambiar su colocación propia. Un hijo retenido se salta solo si se cumple TODO: (1) mismo sello, (2) mismo ancho y alto calculados, (3) sigue fuera de la ventana de recorte con el mismo predicado que el recorte, (4) si se movió, la traslación es entera exacta (posición nueva, posición registrada y extensiones enteras), y (5) el origen absoluto del contenedor es el del registro (las extensiones se guardan relativas a él). Lo que se salta se traslada: su `layout`, el registro (`left/top`, extensiones) y su aporte a las extensiones; el movimiento se anota en el diario (`recordLayoutChange`), así que un fallo de la travesía lo revierte. Cualquier condición que falle cae al recorrido completo del hijo.
- La condición 5 es defensa en profundidad: la huella de Flexily incluye `absX/absY`, así que si el contenedor se mueve sus hijos se recalculan (sello distinto) y la condición 1 ya los descarta; ninguna escena del diferencial llega a depender solo de la 5 (quitarla no hace fallar la prueba, quitar la 1 sí).
- **Contadores.** `retentionStats.shiftedChildren` (nuevo) junto a `skippedChildren`.
- **Medido** (`frame-breakdown --transport=direct --frames=300 --warmup=60`, 3 corridas, máquina cargada por otros agentes; "antes" = misma base con la retención de layout y la caché de contadores desactivadas):

| Escena | antes avg / p50 / p95 / p99 / max (ms) | después avg / p50 / p95 / p99 / max (ms) |
|---|---|---|
| long-list-5000-height | 5.43–5.56 / 5.27–5.37 / 6.17–6.37 / 7.7–9.8 / 9.8–13.7 | 3.84–3.87 / 3.72–3.73 / 4.44–4.50 / 5.0–5.1 / 6.5–11.7 |
| long-list-5000-color | 2.90–2.92 / 2.83–2.85 / 3.22–3.26 / 3.7–3.8 / 3.9–4.0 | 2.83–2.89 / 2.79–2.80 / 3.07–3.44 / 3.6–3.7 / 3.8–7.0 |
| scroll-heavy | 2.91–2.97 / 2.79–2.83 / 3.63–3.78 / 4.0–4.5 / 4.4–5.0 | 2.95–2.96 / 2.81–2.83 / 3.67–3.78 / 4.0–4.2 / 4.2–6.7 |
| hover-transition | 2.05–2.12 / 2.00–2.05 / 2.41–2.62 / 2.9–3.1 / 3.4–3.8 | 2.02–2.14 / 1.97–2.09 / 2.44–2.49 / 2.8–3.0 / 3.0–3.9 |

  `layoutWritebackMs` (recorrido) en la escena de alturas: avg 2.32–2.46 → 0.79–0.83 ms (p50 2.2 → 0.7). Las demás escenas no cambian (no tienen cambios de layout con la época vigente). Los tirones de GC que había visto la auditoría (p99 19 ms, máx 86 ms) no aparecieron en ninguna de las dos configuraciones en esta máquina (p99 ≤ 10 ms antes); lo que sí bajó es el p99 y el máximo típico del caso de alturas (≈ 8–10 → 5 ms y ≈ 10–14 → 6.5 ms), de modo que no hay evidencia propia de que la poda del recorrido elimine esos picos. Una corrida suelta llegó a 11.7 ms de máximo en el mismo escenario (ruido de la máquina).

#### 2. Cómputo de daño muerto (eliminado)

`accumulateNodeDamageScalars` / `accumulateNodeDamage` escribían en `state.pendingNodeDamageRects`, campo que `buildWalkState` no pone, así que se asignaban rects por nodo cambiado y se tiraban.

- **Intención original.** Sí había consumidor y estaba conectado: en `4ee6d10` (2-pass retained DFS) `buildWalkState` pasaba `pendingNodeDamageRects: s.pendingNodeDamageRects` y el recorrido de entonces empujaba la unión previo/nuevo de cada nodo cuya geometría cambió; `applyPendingNodeDamage` (`paint-layer.ts`) lo consume al preparar cada capa y marca daño en la capa que contiene las operaciones de ese nodo. Ese refactor quitó el cable de `buildWalkState` y dejó el escritor detrás de un `(state as any)` que escondía el error de tipos. Es una regresión latente real, no código ajeno.
- **Consecuencia visible.** Ninguna encontrada. Se volvió a conectar de forma temporal y se comparó con el estado actual en 8 semillas del diferencial de 110 frames (936 frames): 378 frames cambian lo que se registra (`fullRepaint` pasa a true, el rect sucio de la capa crece), es decir, conectarlo repinta más, no menos, y no es idéntico bit a bit en el registro de daño. Y el estado actual da los mismos píxeles que un montaje nuevo en 4 casos de contraste (capa promovida de 680x480 con salto de ancho, salto de alto, encogimiento y alto solo, cada uno con y sin cambio de color de un vecino en el mismo frame; frame incremental contra montaje nuevo del estado final): 0 píxeles distintos. La razón: en un frame con cambio de layout las operaciones de la capa cambian y la capa sale con daño amplio (el rect sucio observado cubre toda la capa), de modo que la transición por nodo no añade nada.
- **Decisión.** Borrar el camino completo (ambos escritores y sus dos llamadas en la travesía, más `damageRectForLayoutTransition` / `isNonEmptyLayoutRect`, que solo sostenían a los escritores). La cola viva (`CompositeFrameState.pendingNodeDamageRects`, alimentada por las marcas de daño visual y consumida por `applyPendingNodeDamage`) no se toca. `grid-interaction.test.ts` usaba el ayudante como oráculo de geometría y ahora lo lleva local; se retiraron sus dos tests unitarios de `layout.test.ts`. Pendiente de decisión de diseño, no tocado: si en el futuro las capas pasan a reparar por regiones también tras cambios de layout, el daño de transición tendría que volver a conectarse en `buildWalkState` (la prueba de píxeles del punto anterior sería el primer fallo).

#### 3. Contadores de estabilidad solo sobre candidatos (hecho)

`updateLayerStabilityCounters` recorría todo `nodeRefById` en cada frame pintado. Ahora cachea (WeakMap por mapa) la lista de nodos que pueden pasar su filtro (no texto/raíz, `_layerKey` definido y "bg"/"root"/vacío, fuera de scroll); `destroyed` y el rect siguen leyéndose en vivo. La invariante se escribe en `pipeline-types.ts`: `nodeRegistryEpoch`, que incrementan `traverseFrame` y `resetWalkAccumulators` antes de escribir la membresía de `nodeRefById` o `_layerKey` / `_scrollContainerId` (únicos escritores, comprobado con búsqueda). `layer-stability.test.ts` (200 semillas x 200 frames contra el oráculo) simula en sus eventos lo que hace una travesía, es decir, incrementa la época al cambiar clave, contenedor o membresía; pasa, y con un candidato erróneo sigue fallando. El digest de la escena completa de ese archivo da el mismo valor con la caché y con el recorrido retenido activos y desactivados (`c814bbf2`); ese valor difiere del registrado (`6afcb79e`) por el trabajo ajeno de `pointer-wake` (frames de puntero omitidos), no por este cambio.

#### 4. Marca "hay hijos apilados" por contenedor (omitido)

No se pudo identificar con certeza todos los puntos de invalidación: `sortChildrenByStackingOrder` lee `props.floating` / `props.zIndex` de los hijos, y esos objetos se reescriben por `setProperty`, por `syncResolvedLayout` (clases y estilos por defecto), por `spread`, por asignación directa `node.props = ...` (constructores de escenas, pruebas) y por la resolución de clases de `app` (`Object.assign(props, ...)`). Además, con el punto 1 el orden de un contenedor con scroll ya se reutiliza en los frames de layout (el `sorted` retenido), así que el barrido de 5000 hijos solo queda en frames invalidados y en contenedores sin scroll.

#### Verificación

- Prueba diferencial `loop/retained-layout.test.tsx` (JSX real con señales, backend grabador, 16 semillas x 110 frames, y 1 prueba de no vacuidad): contra una referencia que sube la época del tema antes de cada frame (recorrido completo sin dañar nada) compara ops por capa (con recortes), layout / clave de capa / contenedor / profundidad de todos los nodos, geometría de todos los scroll handles y el resultado de hover sobre una rejilla. Filas fijas, de altura automática con texto, fijas con descendiente que desborda, en fila y con scroll anidado; encabezado y pie que se desplazan, alturas (también fraccionarias), largo de texto, scroll, insertar/quitar, `display:none` en el nodo Flexily, alto/ancho del contenedor y cambio de tema. La referencia debe tener 0 hijos saltados. No vacuidad: ≈ 1600 frames con layout, ≈ 400 con saltos, ≈ 80 mil hijos saltados y ≈ 1.4 mil trasladados.
- **Prueba de mutación.** Sumar 1 al desplazamiento de las extensiones hace fallar 7 de las 16 semillas; quitar la condición del sello hace fallar 3 (hace falta que el último elemento sea una fila con descendiente que desborda; el diferencial lleva ese sesgo); quitar la del origen del contenedor no falla (ver arriba, es inalcanzable por la huella).
- `scroll-frame.test.ts`: el caso "no recorre de nuevo..." ahora espera que tras cambiar el alto de una fila visible se sigan saltando y trasladando las filas fuera de pantalla, y que un cambio estructural sí vuelva a recorrerlo todo.
- Flexily + motor (`bun --conditions=browser test --preload ./solid-plugin.ts packages/engine/src packages/internal-flexily`): 1552 pasan, 1 se omite, 1 falla (digest de `layer-stability`, ajeno, ver 3). `bun run typecheck`: sin errores.
- Las 42 escenas y el golden: idénticos byte a byte a las referencias (`verify3/px`, `verify3/gold`).

### Arranque y memoria

#### A. Arranque en frío: pipelines en segundo plano

- **Problema.** `PipelineRegistry::new` creaba los 21 pipelines al iniciar. Con la caché de shaders de Metal fría (primera ejecución, tras actualizar el SO o al cambiar el texto de un shader) cuesta ~1.5 s y el primer frame llega a 1.6-2.5 s. En caliente son ~10 ms. Revierte la decisión de la ola 1 (círculo, polígono, bézier y cónico eager).
- **Diseño.** `paint/pipelines/mod.rs`: cada pipeline es un `OnceLock` con su constructor (macro `lazy_pipelines!`, accesores `reg.circle()` etc.). `new` crea de forma síncrona solo lo que dibuja el primer frame de cualquier app (medido en una app pequeña y en el showcase): `shape_rect`, `glyph`, `image_transform_premultiplied` y `unpremultiply_pack`. El resto lo crea un hilo `vexart-pipeline-warmup` lanzado en `new` (orden: los de uso común primero, efectos raros al final). Un draw que necesita un pipeline que el hilo aún no creó lo crea él o espera a la creación en curso (`OnceLock`): nunca se construye dos veces y los descriptores son los mismos, así que el resultado es idéntico (escenas y golden byte a byte).
- **Orden de locks.** `SHARED_PAINT` y después el `OnceLock` del pipeline. El hilo solo toma `OnceLock` (y locks internos de wgpu), nunca `SHARED_PAINT`, por lo que la espera de un draw con `SHARED_PAINT` tomado siempre termina.
- **Ciclo de vida.** `Drop for PipelineRegistry` marca cancelación y hace `join` del hilo (el hilo posee un `Arc` del estado y del `Device`; no sobrevive al registro). La persistencia de la caché de pipelines (`PipelineCacheManager::save`, ahora en `Arc`) se ejecuta en el hilo al terminar, solo si no se canceló. Si el hilo no puede lanzarse, todo queda perezoso (correcto, sin adelanto).
- **Módulos de shader.** La creación del módulo (naga) está incluida en el tiempo de cada pipeline (0.3-0.5 ms en caliente); no merece tratamiento aparte, ya va en segundo plano con su pipeline.
- **Medición** (pty, TTFF desde el spawn, mediana de 3-4; frío = el texto de cada shader cambia por ejecución con un hook solo de medición, ya retirado; antes = todo eager):

| App | Antes frío | Después frío | Antes caliente | Después caliente |
|---|---|---|---|---|
| app pequeña | 1550-2276 ms | 550-574 ms | 160-250 ms | 170-225 ms |
| showcase | 1552-2497 ms | 679-709 ms | 218-262 ms | 216-237 ms |

- **Tirones de primer uso.** En caliente un pipeline perezoso cuesta 0.5-0.8 ms (test `test_lazy_first_use_latency`). En frío, un pipeline pedido antes de que el hilo lo alcance cuesta lo mismo que costaba crearlo (20-100 ms), pero solo en la primera ejecución con la caché fría y durante el primer segundo; después todos existen. Es el precio de no bloquear el primer frame.
- **Tests** (`--features gpu-tests`): `test_pipeline_registry_creates_all`, `test_concurrent_requests_share_one_pipeline` (8 hilos, una sola instancia), `test_drop_joins_warmup_thread`, `test_lazy_first_use_latency`.

#### B. Memoria al redimensionar

- **Causa.** Los targets superados por un cambio de viewport se destruyen, pero `target_destroy` devuelve su textura al pool por tamaño (hasta 4 por tamaño, 64 MB). Ese tamaño ya no vuelve a usarse y el TTL del pool avanza solo al presentar, así que en reposo nada se libera.
- **Arreglo.** Nuevo export `vexart_composite_pool_clear` (vacía el pool; `ffi/composite.rs`). `gpu-target-manager.ts` marca `poolStale` cuando reemplaza el target final (del tamaño del viewport) y lo ejecuta al final de ese frame en `pruneLayerTargets`, cuando ya se destruyó todo lo superado. Sin temporizadores en nativo; el dueño (el gestor de targets) es quien sabe que el tamaño cambió. En estado estable no cambia nada (solo se dispara al cambiar el viewport).
- **Medición** (showcase, 200 pasos de arrastre, 4 s en reposo después; `footprint`): inicio 166 MB. Antes: 278-357 MB (+110 a +190). Después: 205 MB (+39). Memoria gráfica 64 MB al final (fresco: 90 MB). Queda +39 MB «Untagged» y +18 MB de heap JS sin recolectar (búferes de lectura y segmentos shm son de otra área; no se persiguió). Por tanto no se alcanza el objetivo de ±10 % de un arranque fresco (205 vs 167, +23 %).
- **Frames estables** (direct, 300 frames): dashboard-1080p p50 2.64 ms, scroll-heavy p50 2.82 ms; el pool no se toca fuera de redimensionados.
- **Test:** `test_pool_clear_releases_textures_of_superseded_viewport`; el clasificador `TARGET_FFI_CLASS` incluye el símbolo nuevo.

#### C. `FontSystem::load_face`

No se hizo: no se tocó `font/system.rs`.

#### Verificación

`cargo test` 240 pasan (266 con `gpu-tests`); `bun run typecheck` limpio; `ffi` + `testing` 301/301; 41 escenas y golden (`.rgba`) idénticos byte a byte a `verify3`. Tras el `git stash` accidental de otro agente se comprobó que las ediciones seguían presentes y se reconstruyó y probó después.

### Puntero, resize y latencia

#### Movimiento del puntero (medido)

Antes, cada movimiento del mouse con algún nodo reactivo despertaba un frame completo aunque no cambiara nada (60 Hz sobre el showcase: 7.2 % CPU, 534 frames internos en 30 s, 0 presentados). Además `hasPointerReactiveNodes` recorría todo el árbol con una clausura por nodo tras cada marca de suciedad no interactiva.

**Regla implementada** (`feedPointer` en `loop/loop.ts`, espejo puro `pointerMotionIsObservable` en `loop/layout.ts`). Un movimiento sin cambio de botón despierta un frame solo si:

1. hay botón presionado o captura de puntero activa (como antes); o
2. el estado retenido puede estar viejo: aún no hubo un frame, hay un frame corriendo, suciedad pendiente, layout sucio, animaciones activas o un frame de interacción pendiente (se despierta como antes); o
3. contra el layout, las transformaciones y los offsets de scroll del último frame, algún nodo observable cambiaría: `_hovered` difiere con `hoverStyle` o handlers de enter/leave, `_active` difiere con `activeStyle`, el puntero está sobre un nodo con `onMouseMove`, o un nodo observable queda fuera de su viewport de scroll con estado de hover/active a limpiar.

Los nodos observables se capturan una vez por frame, de forma perezosa, desde `rectNodes` (`toPointerObserver`: banderas calculadas al capturar, sin `resolveProps` por movimiento). Costo por movimiento: O(nodos observables), independiente del tamaño del árbol; sin nodos observables, O(1). `needsPointerRepaint()` queda con la misma firma (captura o algún observable). `feedPointer` ahora hace él mismo el `requestInteractionFrame` de los movimientos que despiertan (mismo orden: marca sucia y luego empuja), y `mount.ts` ya no lo pide para movimientos. Interruptor interno `loop/pointer-wake.ts` (`setLegacyPointerWake`, no exportado) para la política anterior (despertar siempre).

Los nodos solo pulsables/enfocables (`onPress`, `onClick`, `focusable`) dejaron de contar: su `_hovered` se recalcula completo en cada frame de press/release y nada lo observa entre medias.

**Consumidores de la posición del puntero enumerados** (todos preservados):

| Consumidor | Cómo recibe la posición | Despierta |
|---|---|---|
| `updateInteractiveStates` (hover/active/`hoverStyle`/`activeStyle`, `onMouseOver/Out/Enter/Leave`, `onHoverEnter/Leave`) | frame, `pointer.x/y` | regla 3 (cambio de borde) |
| `onMouseMove` de nodo: `VirtualList` (`headless/collections/virtual-list.tsx`), `useDrag` (slider y cualquier `dragProps`) | frame, mientras `isOver` | regla 3 (sobre el nodo) o 1 (captura/botón) |
| `useHover` / `Tooltip` (`onMouseOver/Out`) y `tabs` styled | borde de hover | regla 3 |
| `useMouse`, `onInput`, `useInput` | `dispatchInput` al momento del evento, no pasan por `feedPointer`; sus señales ensucian solas (regla 2) | n/a |
| Ruteo de scroll (`routeScrollDeltas`) | lee `pointer.x/y` al scrollear; `feedScroll` ya despierta | n/a |
| Captura (`setPointerCapture`, `useDrag`) | `hasRecentInteraction` y regla 1 | siempre |
| `useInteractionLayer` / capas de interacción | modo por nodo, cambia con handlers de press/drag | regla 1 |

`pointer.dirty` se sigue fijando en cada movimiento: un frame posterior por otra causa procesa la posición más reciente, igual que antes.

**Tests** (`loop/pointer-wake.test.tsx`, 6 tests con `mount` + componentes JSX reales + `useDrag`, comparando contra la política anterior): 40 movimientos sin cambio de hover = 0 frames (antes > 0); entrada/salida de hover con anidados (A, interior, salir del interior quedando en A) = mismos eventos y mismo número de frames que antes; con `onMouseMove` = mismas llamadas y frames; press/drag/release con captura = mismos drags y frames; un layout que mueve un nodo bajo el puntero quieto no actualiza el hover hasta el siguiente movimiento, igual que antes (y ese movimiento sí lo actualiza); y píxeles idénticos (readback del target) tras cada paso de un recorrido de 14 eventos contra la política anterior.

**Frames saltados y estabilidad de capas.** El digest pinneado de `layer-stability.test.ts` ("scripted scene") cambió de `6afcb79e` a `c814bbf2`. Causa exacta: de los 160 frames del guion, 28 son movimientos de puntero sobre contenido estático (sin cambio de hover) que antes corrían un frame sin efecto (registros `begin/reuse`) y ahora retornan antes (registro vacío). Comparado con la política anterior (reproduce `6afcb79e` con `setLegacyPointerWake(true)`): 132 frames idénticos, 28 saltados, 0 frames con paint/reuse distinto y 0 diferencias en el conjunto de capas automáticas de los 160 frames. Los contadores de estabilidad cuentan frames, así que un frame sin efecto sumaba +1 "estable" a todos los nodos: mover el mouse sobre una UI quieta promovía capas por sí solo. Con el cambio esa promoción espera a frames con contenido, como ocurre sin mouse; los píxeles no cambian (test de píxeles arriba). El digest se re-pinneó con un comentario que lo explica.

**Resultado** (showcase, `idle-mouse` 30 s, pty): CPU 7.2 % -> 2.2 % (reposo sin mouse 0.25 %); frames durante la medición 0. El 2 % restante es parseo/despacho de 60 eventos/s. `frame-breakdown --scenarios=hover-transition` (300 frames, 1080p, `direct`): 300 emitidos, p50 1.87 ms, p99 2.95 ms; cada movimiento cambia de celda, por eso el camino es el mismo de antes. 42 escenas + golden: idénticos byte a byte.

#### Resize (medido)

Antes, cada evento corría `frame()` síncrono y reconstruía las capas. Ahora (`loop/loop.ts`, `drainResize`): a lo más un resize+frame en vuelo. Con el loop ocioso el evento se procesa de inmediato; mientras hay uno en vuelo solo se guarda el último tamaño, y un `setTimeout(0)` (sin debounce) lo renderiza justo al ceder el turno, de modo que los tamaños superados nunca se renderizan y el último siempre sí. Suspendido, el estado se aplica sin frame (como antes). El frame se hace en un microtask del mismo turno, **después** de todos los suscriptores de `onResize`: antes el frame del loop corría antes que el handler de la app (`useTerminalDimensions`), y cada evento producía dos frames (uno con el viewport nuevo y contenido viejo, otro con el contenido nuevo). Es un cambio de contrato menor: un `emitResize` síncrono ya no tiene el frame hecho al retornar, sino al siguiente `await`/microtask (se ajustaron `resize-presentation-fixture.ts` y `ffi/node-grid-lifecycle.test.ts`).

Test (`loop/resize-coalesce.test.ts`): un resize = un frame con el tamaño nuevo en el mismo turno; 60 eventos encolados como macrotareas = primer tamaño, último tamaño y a lo más 3 tamaños distintos, último frame con el tamaño final; ráfaga síncrona de 30 = 1 frame inmediato + 1 con el tamaño final; resizes separados por un turno = uno por evento.

Showcase, 200 eventos SIGWINCH cada 16 ms (pty, mismo harness):

| | Antes | Ahora |
|---|---|---|
| Frames internos | ~2 por evento (par resize + seguimiento) | 197 (1 por evento) |
| CPU durante la ráfaga | 80.9 % | 71.2 % |
| Evento -> frame p50 / p99 / max | 11.4 / 130 / 294 ms | 10.6 / 39.8 / 59.9 ms |

Con el microtask el trabajo por evento se reduce a un frame; a 16 ms entre eventos, un frame de ~8 ms más el costo de reconstruir capas sigue dejando la CPU alta durante la ráfaga (el costo por frame de reconstrucción de targets pertenece al gestor de GPU, fuera de este alcance).

#### Latencia al teclear (diagnóstico, sin cambio)

Medición original: 150 teclas en Input + Textarea, p50 14.8 ms, p90 73, p99 267, max 297. **No se reprodujo**: con el árbol actual y el harness bajo `bench.lock`, dos corridas de 150 teclas dan p50 14.4 / p90 15.8-16.8 / p99 17.2-20.2 / max 20.3-20.9 ms, con y sin sonda. La sonda (precarga en scratch: sumidero de perfil de frames, escucha de `stdin`, monitor de deriva de timer a 2 ms) muestra, del lado del proceso, tecla -> fin de frame con p50 14.2 ms y un único tope de 67 ms (arranque; el máximo de frame, 57 ms, es el primero), 113 pausas > 12 ms (casi todas del propio frame, ~12.5 ms p50: el frame de Input + Textarea es el piso de la latencia) y ninguna fuera del arranque por encima de 36 ms.

Lo que sí se puede afirmar: (1) el piso de ~14 ms = ~2 ms de espera `nudge`/`setTimeout(0)` + ~12.5 ms de frame; (2) las salidas de 73-297 ms vinieron en ráfagas de 3-4 teclas consecutivas (74/267/128/40; 105/107...), patrón de una sola pausa larga que retrasa varias teclas, no de costo por tecla, lo que descarta glifos nuevos (0.73 ms), el tope de 17 ms y la espera de 4 ms del anillo shm; (3) la corrida original usaba la copia `p3-misc/repo` sin la serialización por `bench.lock` de los demás agentes. La explicación más probable es contención de CPU del sistema (otros procesos de benchmark/cargo durante la medición) o una pausa de GC/JIT; no pude confirmar GC porque `PerformanceObserver('gc')` no entrega entradas en Bun. **Propuesta**: repetir la medición bajo el candado con la sonda (`p3-impl-pointer/probe.ts`) añadiendo `Bun.gc` verbose / `bun:jsc` heap stats si reaparece una cola; si lo hace y coincide con pausas del monitor de deriva, es GC y la acción sería reducir asignaciones por frame de texto, que sí requeriría decisión. No se cambió código.

#### Verificación

- `bun run typecheck`: sin errores. `bun run api:update`: sin cambios en `packages/*/etc/*.api.md` ni `types/*.d.ts` por este cambio (el único diff, `internal-flexily/types/node-zero.d.ts`, es del trabajo de Flexily).
- Suites engine + headless + styled: 1090 pasan; fallos ajenos: clasificación de símbolos nativos (otro agente en curso).
- 42 escenas y golden: idénticos byte a byte a las referencias. Sin dependencias nuevas.

### Arranque: caché de transformación JSX

Fecha: 2026-12-07. Bun 1.4.5, Apple Silicon. Medido con el arnés PTY (`first_frame_ms`, primer frame desde el spawn), caché de Bun caliente, tomando la mediana de 5-6 corridas.

#### Diagnóstico

El JSX se compila con Babel (`babel-preset-solid` universal + `@babel/preset-typescript`) en cuatro sitios, todos sin caché y todos con `require("@babel/core")` al registrar el plugin:

| Sitio | Quién lo usa | `moduleName` |
|---|---|---|
| `solid-plugin.ts` (raíz, vía `bunfig.toml`/`--preload`) | showcase, ejemplos, `bun run test` | `@vexart/engine/jsx-runtime` |
| `scripts/solid-plugin-dist.ts` → `dist/solid-plugin.ts` (`vexart/solid-plugin`) | apps de consumidores | `vexart/jsx-runtime` |
| `packages/app/src/cli/solid-plugin.ts` | `vexart build` | `vexart/jsx-runtime` |
| plugin de esbuild en `scripts/build-dist.ts` | `bun run build:dist` | `@vexart/engine/jsx-runtime` |

Reparto del costo (script aparte sobre los 79 `.tsx` de `packages/`): importar `@babel/core` ≈ 22 ms y los presets ≈ 27 ms; la primera transformación (resolver y montar la configuración) ≈ 100 ms contando lo anterior; después ≈ 5 ms por archivo. Con 58 archivos son ≈ 400 ms por arranque desde el código fuente, de los cuales ≈ 100 ms son carga/inicialización de Babel y ≈ 300 ms transformaciones repetidas de archivos sin cambios.

#### Diseño

Un único módulo compartido, `packages/app/src/cli/jsx-transform.ts` (`createJsxTransform({ moduleName, sourceMaps, cacheDir? })`), usado por los cuatro sitios. `build-dist` lo copia a `dist/jsx-transform.ts` (y lo añade a `files`) porque `dist/solid-plugin.ts` se publica como `.ts` suelto. No es API pública (no se exporta desde `public.ts`; `api:update` sin diferencias).

- **Clave** = SHA-256 de: versión de formato, opciones (`moduleName`, `sourceMaps`, opciones del preset TS), ruta absoluta del archivo (el source map inline la incluye), contenido, y la huella de toolchain: `name@version` de `@babel/core`, `babel-preset-solid` y `@babel/preset-typescript` y de toda su clausura de `dependencies` (57 paquetes, incluidos `babel-plugin-jsx-dom-expressions`, el plugin de TypeScript, parser y generator), resueltos con la misma búsqueda de `node_modules` que Node y siguiendo symlinks (≈ 5 ms, una vez por proceso). No se incluye la versión de Bun: la salida es JS puro de Babel y no depende de ella.
- **Valor**: archivo `<clave>.js` con cabecera `vexart-jsx-cache <formato> <bytes> <hash>` y el código transformado tal cual (con el source map inline, igual que antes). Una cabecera, longitud o hash que no coincide es un fallo de caché y se reescribe.
- **Ubicación**: `VEXART_JSX_CACHE=0|off|false|disable` la desactiva; `VEXART_JSX_CACHE=<dir>` la reubica; por defecto `<proyecto>/node_modules/.cache/vexart-jsx/` (proyecto = ancestro más cercano del cwd con `node_modules`), y si no hay, el directorio de caché del SO (`~/Library/Caches/vexart/jsx`, `$XDG_CACHE_HOME`/`~/.cache/vexart/jsx`, `%LOCALAPPDATA%`).
- **Escrituras**: archivo temporal único (`pid` + aleatorio) y `rename` atómico; procesos concurrentes convergen en la misma entrada (misma clave, mismo contenido). Si el directorio no es escribible el proceso sigue sin caché; la salida nunca cambia.
- **Carga perezosa de Babel**: `@babel/core` solo se carga en el primer fallo. Test: una corrida con todo en caché no lo carga (`require.cache`).
- **Poda**: solo tras una escritura (única forma de crecer) y como mucho una vez al día (marcador `.pruned`): borra entradas sin uso hace 30 días y temporales de más de un día, y si el total pasa de 64 MiB borra las más antiguas hasta 48 MiB. Los aciertos refrescan el mtime como mucho una vez al día (un `utimes` por entrada y día).
- **Configuración de Babel del proyecto**: si hay `babel.config.*` en el cwd, o `.babelrc*`/`package.json#babel` entre el archivo y su `package.json` más cercano, se salta la caché (el comportamiento actual de Babel las aplica y la clave no las captura). No se cambió ese comportamiento.

#### Resultados (`first_frame_ms`)

| Escenario | Sin caché | Caché fría (1.ª vez) | Caché caliente |
|---|---|---|---|
| Fuente, app pequeña (`bun run` con preload) | 640-700 ms | 1408 ms* | **~200 ms** (173-254) |
| Fuente, `examples/void-showcase.tsx` | ~680 ms | ~720 ms | **~215 ms** |
| Consumidor con `dist` (Babel sobre el JSX de la app) | 258 ms | 277 ms | **133 ms** (≈ app precompilada, 135 ms) |
| `bun test` de un archivo `.tsx` pequeño | 0.20 s | 0.25 s | 0.07 s |

\* la primera corrida de la sesión incluye además enfriamiento del sistema de archivos; la fría "limpia" del showcase es 717 ms. El sobrecoste de la corrida fría frente a no usar caché es de 20-50 ms (huella + escritura).

El ahorro es mayor que el estimado (400 ms → 450-480 ms) porque además se eliminan la carga de Babel y su calentamiento de JIT/GC. `bun run test` completo: 147 s con la caché caliente (corrida única; dominada por pruebas de render/tmux, no por la transformación).

#### Verificación

- `packages/app/src/cli/jsx-transform.test.ts` (15 tests, sin mocks): acierto = bytes idénticos al primer resultado; salida con caché idéntica a la salida sin caché; fallo ante cambio de contenido, de ruta, de `moduleName` y de `sourceMaps`; fallo ante cambio de versión de `babel-preset-solid` (proyecto temporal con `package.json` editable) y acierto al volver; entradas corruptas (truncada, byte alterado, sin cabecera, vacía, con sufijo, sin cabecera de línea) son fallos y se reescriben idénticas; 8 procesos Bun concurrentes convergen en una entrada válida sin temporales; corrida 100 % en caché no carga `@babel/core`; configuración de Babel del proyecto salta la caché; directorio no escribible degrada sin cambiar la salida; variable de entorno; poda por edad, por tamaño, límite de frecuencia y refresco por acierto; y equivalencia byte a byte de **todos** los `.tsx` de `packages/` y `examples/` entre transformación sin caché, escritura y lectura.
- `bun run typecheck`: sin errores. `bun run api:update`: sin cambios en `packages/*/etc/*.api.md` ni `types/*.d.ts`.
- `bun run test` (con trabajo ajeno a medio editar): 2063 pass / 12 fail. Los 8 conocidos (tmux-grid ×3, dual-barrel, tmux-collections ×1, tmux-styled-overlays ×2, tmux-interaction ×1) más: `layer-stability.test.ts` "scripted scene" (falla igual con `VEXART_JSX_CACHE=0`; área del bucle del motor, ajena) y `grid-oracle.test.ts` (timeout de 5 s al lanzar el navegador; 3 corridas aisladas posteriores pasan, con y sin caché). `dual-barrel`: antes y después falla en `main` porque no existe `dist/`; construyendo `dist` con los scripts modificados (`VEXART_OUTPUT_DIR`) y apuntando `VEXART_CONSUMER_DIST` a él **pasa**, es decir, el reconciliador único y la resolución de módulos siguen intactos en el paquete publicado.
- `vexart build` (`solidJsxPlugin` con `Bun.build`) y `bun run scripts/build-dist.ts` funcionan con el módulo compartido.

#### Decisiones pendientes / notas

- `VEXART_JSX_CACHE` es una variable de entorno nueva y documentada (`docs/getting-started.md`); no hay flag de CLI ni opción exportada nueva. Si se quisiera `vexart build`/`dev --no-cache`, o exponer `createJsxTransform`, es API pública: no se hizo.
- Camino de prebuild para consumidores: ya existe `vexart build` (`Bun.build` con el plugin, que ahora usa la caché); no se documentó como flujo de arranque rápido porque no se verificó que el bundle resultante conserve la resolución del binario nativo (`libvexart`). Con la caché caliente el consumidor llega a 133 ms, igual que precompilado, así que el prebuild deja de ser necesario para el arranque.
- Sin dependencias nuevas; `bun.lock` sin cambios.


## 3. Verificación final del árbol completo

Árbol de trabajo sin confirmar sobre `main` (`cd662a9`). Solo se verificó; el único cambio de código fue la guarda de emisión de `scripts/frame-breakdown.tsx` (ver "Gates"). Los números salen del arnés PTY de la auditoría (`pty_run.py`, que hace de terminal Kitty), con otros procesos del escritorio en marcha (carga 4–5).

- **Higiene.** `Cargo.lock` cambia solo porque `adler2` pasa a dependencia directa de `libvexart` (ya estaba de forma transitiva; ningún crate nuevo); `bun.lock` sin modificar; sin archivos temporales. `cargo build --release` y `bun run typecheck` limpios.
- **`cargo test`:** 240 pasan, 0 fallan.
- **`bun run test`, 5 corridas completas** (2079 tests: 2064 pasan / 6 omitidos / 9 fallan; luego 2065/6/8, 2065/6/8, 2064/6/9 y 2065/6/8). Los 8 fallos de `main` aparecen en todas (dual-barrel porque no existe `dist/`; tmux-grid ×3, tmux-collections ×1, tmux-styled-overlays ×2, tmux-interaction ×1, porque este equipo no tiene `tmux`). Ningún fallo nuevo y consistente. Dos intermitentes, uno por corrida (1 de 5 cada uno), ambos solo en la corrida completa:
  - `tmux-presentation.test.ts` "tmux SHM frames match normal full-frame pixels and lifecycle updates" (corrida 1): `shm_open failed for /vx-…-s2-g1` en el lector del test. 8 corridas del archivo solo: 2/2 pasan en todas; `packages/engine/src` entero 4 veces (946 pasan, 1 omitido, 0 fallan). Causa raíz (reproducida de forma determinista): el presentador tmux SHM tiene un tiempo de espera de consumo de 1000 ms (`timeoutMs ?? 1000` en `tmux-shm-presentation.ts`, sin cambios desde `aa91473`, igual en `main`); si el proceso padre del test (el lector) no atiende la tubería durante más de 1 s, el hijo falla cerrado, desvincula los segmentos sin leer y el lector solo ve `shm_open failed`, con el error real (`timed out after 1000ms waiting for terminal consumption`) escondido en el stderr del hijo. Se reproduce parando el lector 1,5 s tras el 1.º, 2.º o 3.º chunk (da `s0-g1`, `s1-g1`, `s2-g1`). No es la deduplicación (el camino de placeholder no la usa y el digest es `thread_local`; el fixture corre en un proceso aparte, así que no hay estado nativo compartido con otros archivos de test) ni el reaper (no hace nada en macOS). El test ahora adjunta el stderr del hijo cuando el lector falla, para que un fallo así sea diagnosticable. Quitar la dependencia del reloj exige decidir si el tiempo de espera de tmux pasa a ser configurable (p. ej. una opción interna para el fixture) o se cambia su política; queda como decisión abierta. Impacto en una app real: solo con tmux, si el terminal tarda más de 1 s en consumir un segmento (y el cliente sigue adjunto) el presentador falla con ese error; con Kitty SHM el tiempo de espera es infinito. El tráfico `shm` real está verificado aparte (más abajo).
  - `grid-oracle.test.ts` "requires and records a real browser" (corrida 4): tiempo de espera de 5 s al lanzar el navegador bajo carga (el mismo caso visto antes, ajeno a este cambio); solo, 5 de 5 pasan.
  - `layer-stability` "scripted scene" (re-pinneado a `c814bbf2` con justificación, ver "Puntero") pasa en las 5 corridas.
- **`packages/engine/src` con y sin caché JSX** (`VEXART_JSX_CACHE=0` ×2 y caché activa ×2): 946 pasan / 1 omitido / 0 fallan en las cuatro; resultados idénticos.
- **Píxeles.** Las 42 escenas de `scripts/visual-test/scenes` (hay 42 archivos de escena y 42 referencias `.rgba` en `verify3/px`; el "41" de una verificación anterior era un error de conteo o una escena omitida) más el golden del dashboard: idénticos byte a byte a `verify3/px` y `verify3/gold`; segunda corrida idéntica a la primera (determinista). La ruta de lectura `Staged` no se puede elegir fuera de las pruebas (solo `WgpuContext::force_readback_path` bajo `cfg(test)`); la equivalencia con `Mappable` la cubre el test de Rust `mappable_and_staged_readback_return_identical_bytes` (6 tamaños).
- **Transporte `direct` de extremo a extremo.** (a) Bajo un pty, `frame-breakdown --transport=direct` con 6 escenarios: 324 imágenes decodificadas (base64 + zlib, `inflateSync` valida el adler32 y se comprueba `ancho x alto x 4`), 0 inválidas. (b) Motor real con presentación `direct` bajo un pty (arnés de `shm`, 10 pasos): el flujo decodificado es igual (sha256) al readback del frame renderizado en los 5 pasos que cambian píxeles; los 5 pasos idénticos no emiten nada; el redimensionado 640x384 → 800x480 reenvía.
- **Transporte `shm` de extremo a extremo** (arnés `engine-harness.ts | consumer.ts`, modo hash): los 5 pasos con cambios coinciden con el readback, cada uno emite un segmento y lo desvincula, los 5 idénticos (segundo frame completo, dos `markDirty`, frame sin daño, idéntico tras redimensionar) no emiten, el redimensionado reenvía con segmento del tamaño nuevo, 5 anunciados, 0 sobrantes.
- **Comportamiento** (pty, 2 corridas salvo indicación):
  - Hover: una app con un nodo `hoverStyle` y el mouse alternando dentro y fuera desde una zona estática, 40 eventos: 40 frames presentados, latencia evento → frame p50 13.6 ms, máx 19.9, 0 perdidos. Los píxeles de entrada y salida de hover están cubiertos por `pointer-wake.test.tsx` (readback tras cada paso).
  - Reposo con el mouse a 60 Hz sobre el showcase estático (20 s): 2.3 % de CPU, 0 frames; sin mouse 0.22 %; app pequeña con mouse 1.9 %.
  - Arrastre de 200 pasos (SIGWINCH cada 16 ms): sin caída del proceso, el último frame mide 2178x1548 (el tamaño final), `footprint` 167.7 → 206.8 MB y 166.8 → 207.0 MB tras 4 s en reposo (antes 278–357); evento → frame p50 12.0 ms, p99 35.3, máx 55.1, 0 eventos sin frame. App pequeña: 131.6 → 174.5 MB (a 0.8 s).
  - Primer frame, mediana de 7 (caché JSX caliente): app pequeña 143 ms, showcase 214 ms; con `VEXART_JSX_CACHE=0`: 570 y 667 ms; caché fría (directorio nuevo, 2 corridas): 600 / 599 ms y 705 / 722 ms. El caso de caché de shaders de Metal fría no se re-midió aquí (cifras del autor en "Arranque y memoria").
  - Salida: 20 arranques de la app pequeña con `q` justo tras el primer frame (con el hilo de calentamiento de pipelines activo): código de salida 0 las 20 veces, sin cuelgues, tiempo hasta salir 9–12 ms.
- **Benchmarks** (`frame-breakdown`, 3 corridas de 300 frames, 60 de calentamiento, stdout a `/dev/null` en `direct` (solo productor, no es lo que ve el usuario); ningún `invalidReasons`; `totalMs`, tres corridas separadas por `/`):

| Escena | `main` `direct` (promedio, productor, 7.11) | Ahora `direct` (productor): promedio | p50 | p95 | máx |
|---|---|---|---|---|---|
| dashboard-800x600 (omitido) | 1.19 | 1.39 / 1.25 / 1.32 | 1.24 / 1.18 / 1.20 | 2.21 / 1.64 / 1.99 | 6.81 / 5.70 / 3.45 |
| dashboard-1080p (omitido) | ~3.0 (p95 3.6) | 2.57 / 2.57 / 3.16 | 2.52 / 2.55 / 2.71 | 2.98 / 2.84 / 4.06 | 4.57 / 4.85 / 69.0 |
| dirty-region | 3.43 | 2.21 / 2.27 / 2.11 | 2.21 / 2.25 / 2.10 | 2.51 / 2.47 / 2.51 | 3.94 / 11.1 / 3.34 |
| compositor-only | 3.05 | 1.78 / 1.80 / 2.04 | 1.77 / 1.79 / 2.04 | 2.16 / 2.29 / 2.35 | 3.06 / 3.86 / 3.60 |
| hover-transition | 3.45 | 2.18 / 2.07 / 2.16 | 2.09 / 2.03 / 2.08 | 2.97 / 2.45 / 2.67 | 3.51 / 4.09 / 4.11 |
| scroll-heavy | ~4.9 | 2.92 / 2.91 / 2.91 | 2.82 / 2.82 / 2.78 | 3.55 / 3.52 / 3.66 | 4.93 / 4.83 / 5.05 |
| dashboard-1080p-animated | ~6.7 | 3.13 / 3.37 / 3.19 | 3.08 / 3.19 / 3.10 | 3.40 / 4.45 / 3.84 | 5.16 / 11.7 / 5.01 |
| long-list-5000-color | ~6.1 | 2.84 / 2.94 / 2.86 | 2.79 / 2.82 / 2.77 | 3.10 / 3.56 / 3.54 | 4.22 / 8.44 / 4.68 |
| long-list-5000-height | 19–21 (8.33 en 7.11) | 4.07 / 3.77 / 3.82 | 3.69 / 3.70 / 3.70 | 4.50 / 4.34 / 4.40 | 57.9 / 5.75 / 9.42 |
| text-heavy-40 | ~6.7 | 2.54 / 2.61 / 2.58 | 2.51 / 2.55 / 2.52 | 2.82 / 3.14 / 2.87 | 3.82 / 4.13 / 4.42 |

| Escena | `main` `shm` (promedio, 7.3 `HEAD`) | Ahora `shm`: promedio | p50 | p95 | máx |
|---|---|---|---|---|---|
| dashboard-800x600 (omitido) | 2.20 | 1.36 / 1.24 / 1.28 | 1.24 / 1.17 / 1.22 | 2.17 / 1.68 / 1.70 | 3.26 / 2.79 / 2.76 |
| dashboard-1080p (omitido) | 4.00 | 2.59 / 2.62 / 2.91 | 2.56 / 2.56 / 2.62 | 2.84 / 3.10 / 4.07 | 5.00 / 4.27 / 28.4 |
| dirty-region | 3.52 | 2.64 / 2.63 / 2.79 | 2.58 / 2.54 / 2.62 | 3.06 / 3.18 / 3.72 | 4.08 / 5.16 / 12.9 |
| compositor-only | 2.71 | 2.20 / 2.14 / 2.31 | 2.17 / 2.10 / 2.21 | 2.42 / 2.42 / 2.94 | 4.44 / 3.79 / 4.30 |
| hover-transition | 3.65 | 2.90 / 3.26 / 2.85 | 2.73 / 2.94 / 2.72 | 3.80 / 4.17 / 3.37 | 6.21 / 13.3 / 12.1 |
| scroll-heavy | 4.51 | 3.65 / 3.71 / 3.71 | 3.59 / 3.61 / 3.60 | 4.12 / 4.64 / 4.35 | 5.53 / 8.00 / 5.93 |
| dashboard-1080p-animated | — | 3.74 / 3.76 / 3.81 | 3.65 / 3.61 / 3.68 | 4.35 / 4.65 / 4.59 | 7.83 / 5.60 / 6.36 |
| long-list-5000-color | — | 3.47 / 3.53 / 3.50 | 3.43 / 3.44 / 3.44 | 3.71 / 4.18 / 3.88 | 5.14 / 5.19 / 5.26 |
| long-list-5000-height | — | 4.50 / 4.58 / 4.66 | 4.44 / 4.46 / 4.55 | 4.95 / 5.52 / 5.55 | 7.62 / 6.56 / 7.51 |
| text-heavy-40 | — | 3.18 / 3.11 / 3.05 | 3.08 / 3.04 / 3.02 | 4.05 / 3.74 / 3.39 | 9.24 / 5.10 / 4.92 |

  Ninguna escena es más lenta que `main`; las que tienen cifra de `main` mejoran entre 20 y 70 %. Los máximos aislados (69 ms en `dashboard-1080p` `direct`, 57.9 ms en `long-list-5000-height`) son una sola muestra en una sola corrida (ruido del escritorio). `direct` emite 300/300 en las escenas `always`, 0 en `noop-retained` (esperado) y 0 en `dashboard-800x600` y `dashboard-1080p` (idénticas, omitidas): ahora se distingue porque `payloadBytes` ya se rellena en `direct`; antes la guarda las contaba como emitidas. `shm` igual.
- **Gates.** La guarda de emisión de `scripts/frame-breakdown.tsx` quedó unificada: `wrote = presented && payloadBytes > 0` para `direct` y `shm`; las 53 pruebas de `scripts/` (contrato, gate, presupuestos, consumidor `shm`) pasan. `scripts/frame-breakdown-budgets.json` regenerado con la herramienta del repositorio (regla `min x 1.3`; `direct` desde 3 corridas de 300 frames, `shm` desde 3 de 60 con 5 de calentamiento, como el comando del gate). Presupuestos nuevos (ms, antes → ahora), `direct`: dashboard-800x600 1.3 → 1.3, dashboard-1080p 3.5 → 3.0, dirty-region 4.2 → 2.1, compositor-only 3.7 → 1.6, hover-transition 4.3 → 2.3, scroll-heavy 5.5 → 3.1, animated 8.2 → 3.6, long-list-color 6.7 → 3.5, long-list-height 10.1 → 4.3, text-heavy-40 8.2 → 2.9; `shm`: 1.4 → 1.3, 3.6 → 3.3, dirty-region 3.6 → 3.2, compositor-only 3.0 → 2.4, hover 3.8 → 3.2, scroll 4.9 → 4.1, animated 5.0 → 4.4, long-list-color 4.9 → 4.1, long-list-height 8.3 → 6.0, text-heavy-40 4.2 → 3.5. `scripts/perf-baseline.json` con `bun run perf:baseline`: 7.59 ms por frame (antes 8.53), umbral 11.80 ms (antes 13.21). `perf:check`: 3 de 3 pasan; `perf:transport:direct`: 4 de 4; `perf:transport:shm`: 4 de 4 (código de salida 0).
- **API y límites.** `bun run api:update` no cambia ningún `packages/*/etc/*.api.md` ni `types/*.d.ts` públicos. El único `.d.ts` distinto de `main` es `packages/internal-flexily/types/node-zero.d.ts` (el lector `getCalcGen()`); `flexily` es `private: true` y no está en `docs/API-POLICY.md`, así que no es superficie pública. `bun run lint:boundaries`: 30 errores, los mismos 30 de `main`.

## 4. Cambios de comportamiento

Ninguno cambia lo que se ve; sí cambian estos detalles observables por quien integra el motor.

- **La promoción de capas ya no avanza con movimientos del puntero sobre contenido estático.** Antes un movimiento sin efecto corría un frame vacío y sumaba +1 "estable" a los contadores de todos los nodos, de modo que mover el mouse sobre una UI quieta promovía capas por sí solo. Ahora la promoción espera a frames con contenido, como ocurre sin mouse. Los píxeles no cambian (prueba de readback tras cada paso). El digest pinneado de `layer-stability` ("scripted scene") cambió de `6afcb79e` a `c814bbf2` por esta razón (ver "Puntero").
- **`emitResize` hace el frame en un microtask**, después de todos los suscriptores de `onResize`, y los resizes se unen (a lo más uno en vuelo; el último tamaño siempre se renderiza). Un `emitResize` síncrono ya no tiene el frame hecho al retornar sino en el siguiente `await`.
- **Variable de entorno nueva `VEXART_JSX_CACHE`** (`0|off|false|disable` la desactiva; una ruta la reubica; por defecto `node_modules/.cache/vexart-jsx` o el directorio de caché del SO). Documentada en `docs/getting-started.md`. No es API pública exportada.
- **Pipelines de pintura creados de forma perezosa:** 4 síncronos y 17 en un hilo `vexart-pipeline-warmup`. Con la caché de shaders fría puede haber un único tirón de 20–100 ms la primera vez que se dibuja un efecto raro antes de que el hilo lo alcance; con la caché caliente son 0.5–0.8 ms.
- **`direct`:** el flujo zlib se emite en bandas con `Sync flush` (sigue siendo un único flujo zlib válido, mismo contenido decodificado); las estadísticas nativas de `direct` ahora se llenan (`payload_bytes`, `compress_us`, `write_us`), de modo que un frame `direct` idéntico se informa como omitido, igual que en `shm`.
- **Hijos recortados retenidos con cambios de layout** y **camino de daño por nodo eliminado** (sin efecto visible; ver "Motor").

## 5. Pendiente / no hecho

- **Emisión parcial con `a=f`** (solo las filas cambiadas): requiere pruebas visuales en terminales reales (Ghostty, Kitty, WezTerm). Importa más tras la sección 6: el costo de `direct` crece con los bytes que viajan por el pty y se decodifican, y enviar solo lo cambiado es lo que más lo reduce.
- **Original (`main` anterior a la auditoría) de extremo a extremo: nunca se midió.** Las mejoras de `direct` de este documento son de CPU del productor; cuánto mejoró lo que ve el usuario con `direct` no está medido.
- **Quitar el `a=d` por presentación y la salida sincronizada** (`beginSync`/`endSync`): idem, depende del comportamiento del terminal.
- **Presupuestos de memoria** para el atlas de glifos, los sprites y la caché de imágenes.
- **Copias de archivos de fuente** (`FontSystem::load_face`): no se tocó.
- **~39 MB restantes tras un arrastre de redimensionado** (+23 % sobre un arranque fresco; memoria «Untagged» y ~18 MB de heap JS sin recolectar): no se persiguió.
- **Marca de "hay hijos apilados" por contenedor** (caché de la bandera de apilamiento): omitida; no se pudieron enumerar con certeza todos los puntos de invalidación (ver "Motor", punto 4).
- **Sumas de hermanos desplazados perezosas** (`lazy sibling shifts`): no se hizo.
- **`EAGAIN` cuando stdout es un pipe no bloqueante** con `direct`: la escritura nativa falla (previo a esta pasada; el benchmark bajo `script`/pty o con `/dev/null` no lo sufre).
- **Lectura completa del frame con el cursor parpadeando:** cada parpadeo fuerza una lectura de GPU de frame completo.
- **Test intermitente `tmux-presentation` (`shm_open failed`)** en la corrida completa: no reproducido aislado; pendiente identificar qué segmento se pierde.
- **Latencia al teclear:** si la cola larga reaparece, repetir con sonda de GC (ver "Puntero, resize y latencia").

## 6. Extremo a extremo en Ghostty 1.4.0: `direct` frente a `shm` (2026-12-08)

**Método.** El motor corre en la ventana real de Ghostty 1.4.0 (macOS, Apple M1). Cada frame se enmarca con una consulta DSR (`ESC[5n`) cuya respuesta solo llega cuando el terminal parseó todo lo anterior; el tiempo es desde el inicio de la emisión hasta esa respuesta ("terminal procesó"). Dos corridas por celda. Datos y guiones: `scratchpad/e2e/` (`res_big.jsonl`, `res_small.jsonl`, `res_synth.jsonl`, `cpu_*.log`, `analyze.py`, `synth.ts`).

p50 en ms, 1920x1080, rango de dos corridas, `direct` frente a `shm`:

| Escena | `direct` | `shm` | Razón |
|---|---|---|---|
| small-change | 8.9–12.1 | 5.5–6.3 | ~1.6–1.9x |
| dashboard-animated | 9.8–15.1 | 5.3–5.7 | ~1.8–2.6x |
| text-heavy-40 | 6.2–7.5 | 4.1–9.0 | ~0.8–1.8x (una corrida `shm` con ruido) |
| gradient-shift | 12.3–13.0 | 4.2–5.5 | ~2.4–3.1x |
| noise-grid | 16.6–30 | 9.7–13.2 | ~1.7–2.3x |

- Tiempo de productor dentro del terminal real (small-change): `direct` 5.3–7.8 ms, `shm` 4.2–4.8 ms. FPS en serie: `direct` 63–82, `shm` 129–177. A 60 fps pautados `shm` aguanta; `direct` cayó a 38–47 fps en noise-grid. CPU de Ghostty ~35 % menor con `shm`.
- Contenido incompresible (sintético, 1920x1088): `direct` envía 11.97 MB por frame, 94–169 ms de p50 (5–10 fps); `shm` ~2 ms.
- 960x680 (small-change): `direct` 4.0–4.5 ms, `shm` 2.5–2.6 ms.

**Veredicto.** Con un terminal local que soporta `t=s`, `shm` es más rápido de extremo a extremo: ~1.6–2x en cambios pequeños y ~2–3x en cambios de frame completo, con menos CPU en el terminal; `direct` se degrada mucho con contenido incompresible. `direct` sigue siendo la única opción por SSH, en tmux sin SHM local y en terminales sin `t=s`. Las cifras `direct` "iguales o mejores que `shm`" de las secciones anteriores eran del lado del productor con stdout a `/dev/null`.

**Límites.** Dos corridas por celda y ruidosas (una corrida `shm` de text-heavy-40 llega a 9.0 ms); no incluye la subida a GPU de Ghostty (igual para ambos); no se midió tmux ni SSH; el original de `main` no se midió de extremo a extremo. Un pipe normal no sirve de consumidor de `direct` (la escritura nativa falla con EAGAIN al volverse no bloqueante), por eso el arnés usa un pty.

**Arnés corregido** (7.12 de `docs/perf-audit-2026-12.md`): `direct` corre detrás de un consumidor integrado bajo un pty y el reporte trae `totalMs` y `e2eMs`. Con los consumidores integrados, `shm` sale más rápido de extremo a extremo en las ocho escenas dinámicas (p50 e2e `direct` / `shm`: animated 9.3–10.6 / 5.3–5.7, text-heavy-40 8.7–10.3 / 4.3, dirty-region 4.4–5.2 / 3.9–4.2), mismo sentido que Ghostty pero con ventaja menor en cambios pequeños, porque el consumidor integrado no es un terminal.
