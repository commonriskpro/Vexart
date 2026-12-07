# Auditoría de rendimiento — diciembre 2026

Fecha: 2026-12-06. Máquina: Apple Silicon (macOS), Bun 1.4.5, cargo 1.95, build release.
Base: `main` en `729e664` más el cambio de hash descrito en N0.

Cada hallazgo indica cómo se obtuvo: **MEDIDO**, **ESTIMADO** o **LEÍDO** (solo lectura de código).
Los números "backend simulado" no incluyen GPU ni terminal real.

## 1. Resumen

- El frame a 1920×1080 cuesta 4–5.5 ms en ambos transportes. Casi todo es nativo: lectura de píxeles de la GPU (~2.6–2.9 ms) y presentación.
- La capa TypeScript cuesta 0.1–0.2 ms en escenas chicas, pero **crece con el total de nodos del árbol**, no con lo visible: un cambio de altura cuesta 120 ms con 20 mil nodos.
- Hay un **cuelgue real**: cualquier texto con un glifo que la fuente principal no tiene congela el renderizador (N1). Es también lo que cuelga `bun run test`.
- La red de seguridad actual es débil: el CI no corre tests y los chequeos visuales y de rendimiento ya fallan en `main` (sección 6).
- Migrar la capa reactiva de SolidJS a Rust no se justifica: no es donde está el tiempo.

## 2. Línea base medida

### Frame por transporte (1080p, promedio por frame)

| Escena | `direct` antes del hash | `direct` después | `shm` en Ghostty 1.4.0 |
|---|---|---|---|
| dashboard-800x600 | 4.72 ms | 2.55 ms | 2.32 ms |
| dashboard-1080p | 14.83 ms | 4.23 ms | 4.61 ms |
| dirty-region | 15.58 ms | 5.50 ms | 4.05 ms |
| hover-transition | 15.74 ms | 5.22 ms | 4.77 ms |
| compositor-only | 20.32 ms | 3.60 ms | 2.97 ms |

Desglose `shm` a 1080p: lectura GPU 2.6–2.8 ms, copia al segmento ~1.0 ms, escritura 0.02 ms. Ghostty consumió 200/200 frames.

### Escalado de la capa TypeScript (ms por frame, backend simulado, ~54 comandos visibles)

| Escenario | 200 | 1 000 | 5 000 | 20 000 |
|---|---|---|---|---|
| Cambio de altura en una fila | 0.9 | 5.0 | 26 | 120 |
| Frame de scroll | 0.31 | 0.31 | 2.1 | 14.3 |
| Frame sin cambios (sucio global) | 0.13 | 0.28 | 2.8 | 14.4 |
| Cambio de color en un nodo | 0.04 | 0.05 | 0.11 | 1.8 |
| Movimiento de puntero | 0.05 | 0.04 | 0.10 | 1.5 |

## 3. Hallazgos nativos (Rust, `native/libvexart`)

| ID | Hallazgo | Dónde | Costo | Arreglo | Riesgo |
|---|---|---|---|---|---|
| N0 | Hash de dedup byte a byte (FNV-1a). **Arreglado** con XXH3-64, sin commit. | `kitty/frame_cache.rs` | MEDIDO 10.4 ms → 0.4 ms a 1080p | Hecho | — |
| N1 | **Auto-bloqueo en fuentes de respaldo.** `vexart_font_render_batch` toma `SHARED_FONT_SYSTEM` y llama a `layout_text`, que lo vuelve a tomar en `Measurer::measure_char` para cualquier glifo ausente. | `ffi/paint.rs:188-418`, `font/layout.rs:94-105`; mismo patrón en `ffi/font.rs:120-159` (LEÍDO) | MEDIDO: cuelgue permanente con CJK y emoji, 0% CPU en `__psynch_mutexwait` | Resolver respaldos sin retomar el candado; añadir test con glifo ausente | Bajo |
| N2 | Sin caché negativa de respaldo: `find_face_for_codepoint` reescanea y re-parsea todas las fuentes por ocurrencia. | `font/system.rs:112-145` | LEÍDO (no medible hasta N1) | Mapa `(char, peso, itálica) → cara u ausente` | Bajo |
| N3 | La espera de lectura usa `poll(Wait)`, que en wgpu-hal Metal es un bucle con `sleep(1ms)`. Los tiempos caen en escalones de ~2.55 ms (85%) y ~3.8 ms (13%). | `composite/readback.rs:182-199` | MEDIDO el escalón; ESTIMADO 0.3–1.2 ms por frame | Sondeo acotado con `poll(Poll)` + `try_recv`, luego `Wait` | Bajo-medio; ocupa un núcleo durante la espera |
| N4 | El texto se maqueta de nuevo en cada frame. | `ffi/paint.rs:311`, `text/mod.rs:63` | MEDIDO 0.48 ms para 40 líneas / 2160 glifos | Caché de instancias por texto, fuente, tamaño y ancho | Medio (invalidación al cambiar el atlas) |
| N5 | Glifo nuevo: 0.73 ms cada uno; pipelines de círculo, polígono, bézier y cónico se crean al primer uso. | `font/msdf_atlas.rs`, `paint/pipelines/mod.rs:48-59` | MEDIDO glifo; tirón de pipeline sin medir | Precalentar ASCII y pipelines al iniciar | Bajo |
| N6 | Desenfoque de fondo a resolución completa, dos pasadas de hasta 65 muestras, sin reutilizar texturas del pool. | `composite/effects.rs:94-240`, `composite/copy.rs:53` | MEDIDO a pantalla completa: +3.1 ms (r=4), +6.5 (r=16), +9.7 (r=32); 400×300: +0.4 a +1.3 ms | Desenfocar a media o cuarta resolución para radios grandes | Medio; **cambia la imagen** |
| N7 | `shm` no descarta frames idénticos. | `kitty/transport.rs:755` | ESTIMADO ~4 ms por frame duplicado | Reusar el hash de N0 | Medio (contabilidad del anillo) |
| N8 | Cada lote de texto o imagen cierra y reabre la pasada de render. | `text/mod.rs:127`, `composite/image_layer.rs:120,288,455,619` | MEDIDO ~0.15 ms por intercalado; impacto real bajo (un vaciado por capa) | Dibujar dentro de la pasada persistente | Bajo-medio |
| N9 | Lectura no solapada con el frame siguiente, pese a existir dos ranuras de staging. | `kitty/transport.rs:249-300`, `composite/target.rs:19` | ESTIMADO: ocultaría casi los 2.6 ms | Leer el frame N mientras se prepara N+1 | **Alto**; añade un frame de latencia y cambia el contrato síncrono |
| N10 | Código muerto: emisores por capa, región y placeholder directo sin llamador. | `kitty/transport.rs:459,574`, `kitty/placeholder.rs:404` | Sin costo en ejecución | Eliminar (~250 líneas) | Bajo |

Descartados tras medir: las copias `from_utf8_lossy` + `format!` en `direct` (~26 µs por frame de 68 KB); la reutilización de segmentos `shm` (imposible: el terminal los borra al consumirlos; ~0.44 ms del ~1.0 ms son fallos de página); la variación de `compositor-only` (no reproducida en 3 corridas de ~3.5 ms). La caché de pipelines no hace nada en Metal.

## 4. Hallazgos TypeScript

| ID | Hallazgo | Dónde | Costo | Arreglo | Riesgo |
|---|---|---|---|---|---|
| T1 | Flexily no es incremental en la práctica: cada recálculo borra la caché de layout de todo el árbol y lo recorre entero dos veces; el contenedor sucio rehace el bucle por hijo. | `packages/internal-flexily`: `layout-zero.ts:108`, `node-zero-tree.ts:224`, `node-zero.ts:508`, `layout-helpers.ts` | MEDIDO ~5.5 µs por nodo: 26 ms (5k), 120 ms (20k) | Contador de generación en vez de borrado total; caché de márgenes por hijo | Medio (nunca servir layout viejo) |
| T2 | El scroll recorre todo el árbol: `findGridError` sobre cada nodo y `traverseFrame` sobre filas fuera de vista. | `loop/layout-adapter.ts:82`, `loop/composite.ts:157`, `pipeline-damage.ts:94`, `pipeline-traverse.ts:174` | MEDIDO 14.3 ms a 20k (4.7 + 7.8 + 1.8 ms) | Escanear grid solo si hay grid sucio; desplazar offsets cacheados | Medio (hit-test y daño bajo scroll) |
| T3 | Cada tick de animación llama `markDirty()` sin alcance: layout y repintado de todas las capas. | `loop/animation.ts:222,232,310,325`, `reconciler/dirty.ts:103`, `loop/loop.ts:332` | MEDIDO 2.85 ms frente a 0.41 ms con 5k filas | Marcar solo el nodo cuando la propiedad es visual | Medio (ancho y alto sí necesitan layout) |
| T4 | Cada tecla llama `markDirty()` completo aunque no cambie nada. | `mount.ts:174` | MEDIDO 2.63 ms por tecla con 5k nodos | Marcar solo si corrió un manejador o cambió estado | Medio; **cambia un contrato implícito** |
| T5 | Quitar hijos es cuadrático; montar también crece más que lineal. | `ffi/node.ts:583-590,697-712`, `reconciler.ts:812,831` | MEDIDO 20k: 2979 ms desde el frente, 468 ms desde atrás; montar 434 ms | Actualizar índices en lote; sincronizar el padre una vez por lote | Medio |
| T6 | Operaciones cortadas por el borde de recorte van a un destino temporal aunque ya hay scissor. | `ffi/gpu-op-packer.ts:627,1000` | MEDIDO con GPU real: 1.3 → 31 llamadas FFI y 2.8 → 18 ms con 40 celdas por fila | Usar el scissor para rectángulos, texto e imágenes simples | **Alto** (recorte redondeado exacto al píxel) |
| T7 | `updateLayerStabilityCounters` recorre todos los nodos en cada frame; `syncVisualPropsToOps` asigna por nodo. | `loop/paint-layer.ts:148`, `loop/composite-schedule.ts:588` | MEDIDO 1.5–1.8 ms a 20k | Procesar solo nodos con cambio de estado | Bajo-medio |
| T8 | **Bug de corrección en Markdown:** `renderToken(token(), …)` lee el accesor fuera de seguimiento; un token que cambia en el mismo índice no se re-renderiza. Sin test de actualización. | `packages/headless/src/display/markdown.tsx:608` | LEÍDO, sin reproducción | Pasar el accesor al render; añadir test de streaming | Bajo |
| T9 | Markdown re-parsea todo el contenido por actualización. | `markdown.tsx:598` | MEDIDO 0.25 ms por actualización a 50k caracteres | Cachear bloques estables | Medio; prioridad baja |
| T10 | Menores: `filtered()` de Combobox sin memo; Textarea re-renderiza todas las líneas; registro de foco lineal; filas de VirtualList suscritas a `hoveredIndex`. | `inputs/combobox.tsx:88`, `inputs/textarea.tsx:627`, `reconciler/focus.ts:231,259`, `collections/virtual-list.tsx:105,205` | LEÍDO | `createMemo`, claves por línea, `createSelector` | Bajo |

Sin problema tras medir: parser de entrada (100 mil eventos de ratón en ~13 ms), caché de clases (LRU 2048), hit-testing (una vez por frame), reloj de animación compartido.

## 5. Arnés de medición

| ID | Hueco | Remedio |
|---|---|---|
| H1 | Ningún chequeo habría detectado N0: `frame-breakdown-gate` no pone umbral en `direct` y `perf:check` renderiza fuera de pantalla. | Presupuesto para `direct` |
| H2 | Las escenas estáticas saltan codificación y escritura en `direct` tras el primer frame. | Mutar píxeles en cada frame |
| H3 | `shm` con terminal simulado solo emite el primer frame. | Consumidor de prueba que borre segmentos |
| H4 | Las estadísticas de `direct` reportan 0 en compresión, escritura y bytes; `encodeUs` no se lee en TS. | Exponerlas en el perfil |
| H5 | `--transport=file` está muerto en el motor pero sigue en scripts, tests y `AGENTS.md`; revienta en `output/transport-manager.ts:111`. | Eliminarlo |
| H6 | `perf:check` promedia 5 frames contra una base de mayo de otra máquina; `perf:compare` espera una ruta que ya no es la de salida. | Rehacer la base por máquina |
| H7 | `scroll-heavy` no hace scroll: su contenido cabe en el contenedor. No hay escenas grandes, de texto ni de desenfoque. | Escenas nuevas |
| H8 | Corridas paralelas chocan en `/tmp/tge-cadence.log`; el tiempo de GPU no se separa de la lectura. | Ruta por proceso; marcas de tiempo de GPU |

## 6. Estado de los tests antes de tocar nada

| Comando | Resultado |
|---|---|
| `bun run typecheck` | Pasa |
| `cargo test` | 195 pasan, 0 fallan |
| `bun run test` (completo) | **Se cuelga** en `scripts/visual-test/tmux-interaction.test.tsx` (candado en `vexart_font_render_batch`, ver N1) |
| Mismo conjunto, un proceso por archivo | 1307 pasan, 7 fallan, 6 omitidos, 1 archivo colgado |
| `check:retained-cleanup` | Pasa |
| `lint:boundaries` | Falla: 30 errores `no-circular` vía `packages/engine/src/context.ts` |
| `test:golden:check` | Falla: dashboard-800x600, 1.97% de píxeles distintos |
| `test:visual` | Falla y se cuelga: 12 de 13 escenas superan el umbral |
| `perf:check` | Falla: 9.67 ms frente a 6.94 ms guardados (base de mayo, otra máquina) |

Fallos por entorno (4): tres de `tmux-grid.test.ts` (no hay tmux ni TTY) y `dual-barrel.test.ts` (falta `dist/`).
Fallos probablemente reales (3 + cuelgue): `tmux-collections.test.tsx` ("selected list row is not visible"), dos de `tmux-styled-overlays.test.tsx` ("styled dialog did not open") y el cuelgue de `tmux-interaction.test.tsx`.

El CI solo verifica typecheck, `types:check`, `lint:boundaries`, `build:dist` y dos pruebas de consumidor. No corre tests.

No se sabe si los fallos visuales y de golden son regresiones o referencias desactualizadas. Por eso los cambios con riesgo de píxel (N6, T6) necesitan comparación antes/después propia.

## 7. Resultados tras implementar (2026-12-07)

Todo sin commit, en el árbol de trabajo. Verificado contra `HEAD` en un worktree aparte.

### Rendimiento, `HEAD` frente a actual (`direct`, 300 frames, promedio / p95 de `totalMs`)

| Escena | `HEAD` | Actual |
|---|---|---|
| dashboard-800x600 | 4.85 / 5.1 | 1.5–1.7 / 1.95–3.4 |
| dashboard-1080p | 15.4 / 15.6 | 3.1–3.2 / 3.5 |
| dirty-region | 15.5 / 16.4 | 3.5 / 3.9 |
| compositor-only | 14.2 / 14.5 | 3.1 / 3.5 |
| hover-transition | 16.2 / 16.6 | 3.7 / 4.1 |
| scroll-heavy (escena nueva, con scroll real) | 16.85 / 17.3 | 5.0 / 5.4 |
| dashboard-1080p-animated | 18.8 / 19.2 | 6.85 / 7.5 |
| long-list-5000-color | 18.5 / 19.0 | 6.1 / 6.5 |
| long-list-5000-height | 90.7 / 97.4 | 20.8 / 29 |
| text-heavy-40 | 19.25 / 19.7 | 6.7 / 7.05 |

Operaciones estructurales a 20 mil nodos (una corrida): vaciar una lista con `<For>` 3358 → 83 ms; quitar la primera mitad 3154 → 68 ms; barajar 6546 → 183 ms; montar 477 → 27 ms. Scroll con backend simulado: 16.6 → 2.03 ms.

### Estado por hallazgo

| ID | Estado | Nota |
|---|---|---|
| N0 | Hecho | XXH3-64 |
| N1 | Hecho | Un solo dueño del candado; 5 tests con glifos ausentes |
| N2 | Hecho | 2.25 → 0.47 ms por frame con glifos de respaldo |
| N3 | Hecho | −1.0 a −1.3 ms por frame; +~1 ms de CPU por frame (sondeo acotado a 4 ms) |
| N4 | Hecho | 0.33 → 0.06 ms con texto estable; +15% si todas las líneas cambian |
| N5 | Parcial | Pipelines creados al inicio (revierte una decisión de `ARCHITECTURE-AUDIT-V2.md`; arranque en frío sin medir). Precalentado de glifos: solo investigado |
| N6 | Descartado | Cambia píxeles; solo se hicieron mejoras internas idénticas a nivel de byte (ver 7.1) |
| N7 | Pendiente | Dedup en `shm` |
| N8 | Pendiente | Impacto real bajo |
| N9 | Descartado | Cambia el orden y el momento de presentación (ver sección 8) |
| N10 | Hecho | ~347 líneas eliminadas; `vexart_kitty_emit_frame_shm_owned` se conserva (contrato FFI) |
| T1 | Parcial | Sin borrado total de caché: 126 → 73 ms a 20k. Sigue siendo O(hijos del contenedor sucio) |
| T2 | Hecho | Scroll sin layout ni recorrido de filas fuera de vista |
| T3 | Hecho | 3.44 → 0.43 ms a 5k; nuevo `requestFrame()` |
| T4 | Hecho (variante segura) | Una tecla solo marca el árbol sucio si un manejador la consumió |
| T5 | Hecho | Índices de hermanos perezosos + Flexily con hijos en O(1) |
| T6 | Parcial | Solo el subconjunto idéntico byte a byte (ver 7.1) |
| T7 | Pendiente | No hay optimización exactamente equivalente; requiere índice espacial o relajar la semántica |
| T8 | Hecho | Reproducido con test antes de arreglar |
| T9 | Pendiente | Prioridad baja |
| T10 | Parcial | Combobox hecho; Textarea, foco y VirtualList pendientes |
| H2, H5, H7, H8 | Hecho | Escenas nuevas, `file` eliminado, `scroll-heavy` corregido, log de cadencia eliminado |
| H1, H3, H4, H6 | Pendiente | Umbral para `direct`, consumidor `shm` de prueba, estadísticas de `direct`, base de `perf:check` |

Encontrado y corregido durante la implementación: dos defectos de corrección previos en Flexily (tamaño propio viejo al reutilizar layout; estado de líneas `wrap` pisado por un hijo con `wrap` propio, que fallaba incluso en layout desde cero).

### Verificación

| Chequeo | `HEAD` | Actual |
|---|---|---|
| `bun run typecheck` | Pasa | Pasa |
| `cargo test` | 195 pasan | 208 pasan |
| `bun run test` en un proceso | Se cuelga | Termina en 93 s: 1901 pasan, 8 fallan, 6 omitidos |
| `lint:boundaries` | 30 errores | Los mismos 30 |
| `test:golden:check` | 1.97% distinto | 1.97% distinto (referencia vieja) |
| Píxeles `HEAD` frente a actual, 43 escenas (verificación final, 2026-12-07) | — | 41 idénticas byte a byte (40 escenas + golden), 0 distintas, 2 no comparables (`components-button-sizes` y `components-checkbox-switch` se cuelgan en `HEAD`); dos corridas por lado, sin diferencias entre corridas |
| Reportes de API (`api:update`) | — | Un cambio, compatible hacia atrás: `InputSubscriber` devuelve `void \| boolean` (antes `void`). Reportes regenerados. |

Los 8 fallos actuales: tres de `tmux-grid` (entorno), `dual-barrel` (no resuelve `marked` desde `dist/`, igual en `HEAD`), `tmux-collections` ×1 y `tmux-styled-overlays` ×2 (idénticos a `HEAD`) y `tmux-interaction` ×1 (`dragValue()` da 24, se espera > 160). Este último no se puede decidir en `HEAD` porque allí el archivo se cuelga; persiste al revertir todo `packages/engine/src` y Flexily, así que no lo causan esos cambios. No se probó revirtiendo los cambios nativos ni los de headless.

Hallazgo de paso: `vexart_font_render_text` pasaba `!italic` a `find_face_for_codepoint` donde la ruta por lotes pasa `italic` (`ffi/font.rs`). Corregido, ver 7.2.

### 7.1 Última oleada (2026-12-07)

- **Teclas.** Una tecla marca el árbol sucio solo si un manejador la consumió (motor: 846 tests pasaban en ese momento; app: 80).
- **Contadores de estabilidad de capas.** Saturan en 3 y ya no se reserva un rectángulo por nodo. Frame de color con 20 mil nodos: 1.73 → 1.04 ms. Sigue siendo O(N).
- **Desenfoque y filtros.** Blur H/V y filtro en un solo encoder/submit, textura de copia en pool y bind group en caché. Codificación en CPU ~0.45 → ~0.25 ms por desenfoque. 59 + 43 escenas idénticas byte a byte.
- **Texto dentro de la pasada persistente.** 12 intercalados texto/rect: 6.9 → 5.6 ms.
- **Recorte por scissor (T6).** Camino rápido solo para operaciones opacas, de esquinas rectas (rect, borde, efecto sin hijos) y sin sombra, glow, filtro, transformación, backdrop ni opacidad. Las redondeadas o translúcidas quedan fuera porque el camino fuera de pantalla redondea dos veces (diferencias de 1–2 LSB). Benchmark opaco recto, a 0/10/40 celdas por fila: llamadas FFI 1.3/8.8/31.3 → 0.6/0.6/0.6; tiempo 2.06/6.00/16.65 ms → 1.66/1.90/2.44 ms. Filas redondeadas sin cambio; cubrirlas exige un cambio nativo (scissor consciente de texto/imagen o una mezcla equivalente al redondeo). 349 buffers verificados idénticos; test nuevo `packages/engine/src/testing/clip-scissor.test.ts`.

#### Verificación final (mismo día)

- **Píxeles.** Se reconstruyó la biblioteca nativa actual y una copia limpia de `HEAD` (729e664) con su propia biblioteca. 43 escenas (42 de `scripts/visual-test/scenes` + golden), cada lado renderizado dos veces: 41 idénticas byte a byte, 0 distintas, 2 no comparables (cuelgue por candado de fuentes en `HEAD`). Las dos corridas del mismo árbol coinciden entre sí. La alerta anterior (≤1 nivel en ~0.008 % de los píxeles en `effects-opacity`, `grid-dashboard` y `theming-typography`) no se reproduce: venía de una instantánea temprana, no del árbol actual.
- **Typecheck:** pasa. **`cargo test`:** 208 pasan, 0 fallan.
- **`bun run test`:** tres corridas completas seguidas (1950 tests; 6 omitidos): 1942 pasan / 8 fallan en las tres, solo los 8 fallos conocidos. `bun run typecheck` pasa; los siete tests de `image-texture-lifecycle.test.ts` (Defect 13) pasan; `api:update` no cambia los reportes por estos arreglos (única diferencia: `InputSubscriber` pasó a `void | boolean` con el cambio de teclas, pendiente de regenerar al hacer commit).
- **El flake de `clip-scissor` eran dos defectos reales, no estado filtrado entre archivos** (reproducían solos y `compositor-path.test.ts` no deja estado). Ambos corregidos.
  - **`transforms`: uso tras liberación de un sprite (existía en `HEAD`: 12 de 300 renders perdían los sprites transformados; 3 de 300 en el árbol anterior).** `copyGpuTargetRegionToImage` registra el `GpuRasterImage` en un `FinalizationRegistry`, pero las cachés guardaban solo `.handle`; al recolectarse el objeto el finalizador liberaba la imagen nativa mientras la caché seguía usándola y el segundo frame se dibujaba sin las cajas transformadas. Arreglo: dueño único = la entrada de caché. `TransformSpriteRecord` y `BackdropSourceRecord` guardan ahora `image` (el objeto) mientras guardan el handle; `renderOpToRasterImage` (nuevo, interno del packer) devuelve el objeto y `renderOpToImage` queda como envoltorio para los usos dentro de un mismo frame (síncronos: el finalizador solo corre en un turno posterior). La red de seguridad y los tests de Defect 13 quedan intactos. Liberación explícita: todas las rutas pasan por `vexartRemoveImage`, que ya desregistra el token, y los handles nativos son un contador monótono (nunca se reutilizan), así que no hay doble liberación. Test de regresión `packages/engine/src/testing/transform-sprite-gc.test.ts` (GC forzado más un turno entre frames; falla en `HEAD`, pasa ahora). Sonda con GC forzado: 40/40 correctas (antes 0/40).
  - **`images`: carrera con la decodificación asíncrona.** `loop/image.ts` ahora lleva la cuenta de las decodificaciones en vuelo y expone `settleImageLoads()` (interna, no exportada desde los barrels públicos). `captureToBuffer` en `testing/render-to-buffer.ts` la espera antes de interactuar y antes de leer, y pinta un frame más solo si hubo que esperar. Sin esperas fijas. `clip-scissor.test.ts` pasó de fallar 2 de 6 corridas aisladas a 8/8 limpias.
  - Píxeles: 40 escenas más `golden` byte a byte idénticas a `HEAD` tras los cambios (2 no comparables, se cuelgan en `HEAD`).
- **Benchmark `direct`** (3 corridas de 300 frames, 60 de calentamiento, máquina en reposo, `totalMs`), promedio / p95 en ms:

| Escena | Corrida 1 | Corrida 2 | Corrida 3 |
|---|---|---|---|
| dashboard-1080p | 3.01 / 3.62 | 3.02 / 3.68 | 3.20 / 3.98 |
| scroll-heavy | 4.85 / 5.53 | 4.79 / 5.26 | 5.05 / 6.02 |
| dashboard-1080p-animated | 6.64 / 7.30 | 6.65 / 7.45 | 6.77 / 7.45 |
| long-list-5000-color | 6.08 / 6.81 | 6.54 / 7.28 | 6.11 / 6.66 |
| text-heavy-40 | 6.66 / 7.17 | 7.63 / 12.00 | 6.87 / 7.53 |

  Los 11.97 y 9.74 ms de la corrida única de 120 frames eran ruido (ventana corta, probablemente con carga de otros procesos): con 300 frames `long-list-5000-color` queda en 6.1–6.5 ms y la escena animada en 6.6–6.8 ms, igual que las mediciones previas a la última oleada (6.1 y 6.85). No hay regresión. Única salida: `text-heavy-40` en la corrida 2 (p95 12.0 ms) por un pico aislado; las otras dos corridas dan 6.7–6.9 ms.

### 7.2 Cursiva en el glifo de respaldo (2026-12-07)

- **Qué era.** `vexart_font_render_text` (`native/libvexart/src/ffi/font.rs`) llamaba `find_face_for_codepoint(ch, weight, !italic)`. La variable `italic` viene bien de `flags & 1`; la negación estaba invertida desde el commit que introdujo el pipeline MSDF (73bbda9) y no hay intención documentada. Como `scan_for_codepoint` exige caras cursivas cuando el parámetro es `true`, el texto recto buscaba respaldo en cursivas y el texto en cursiva no exigía cursiva. La ruta por lotes (`text_run_cache.rs`) y el medidor de `layout.rs` ya pasaban `italic` sin negar.
- **Arreglo.** Se pasa `italic` tal cual. Sin otras banderas invertidas en `native/libvexart/src` ni en los llamadores TS (`gpu-text-encoder.ts` codifica `fontStyle === "italic" ? 1 : 0` igual para ambas rutas).
- **Alcance real.** `vexart_font_render_text` solo se llama desde `tryRenderText`, que `flush` usa únicamente si la biblioteca no exporta `vexart_font_render_batch`. Con la biblioteca actual todo el texto de la UI va por la ruta por lotes, así que el defecto no afectaba al texto real.
- **Píxeles.** 43 escenas (42 + golden), antes y después con la misma biblioteca nativa reconstruida: 43 idénticas byte a byte, 0 distintas. Es lo esperado: ninguna escena pasa por `vexart_font_render_text`.
- **Tests.** `cargo test`: 211 pasan (+3). Nuevos en `ffi/font_tests.rs`: `test_render_text_forwards_italic_to_fallback_lookup` y `test_render_text_and_batch_resolve_same_fallback_face` (fallan antes del arreglo; usan un codepoint que ninguna cara mapea y leen la entrada de la caché de respaldo que cada ruta registra, así que no dependen de las fuentes instaladas) y `test_italic_fallback_requires_italic_face`. `bun run typecheck` pasa; `bun run test`: 1942 pasan / los mismos 8 fallos conocidos.
- **Queda.** `scan_for_codepoint` no excluye caras cursivas cuando se pide texto recto (solo filtra por peso), así que el respaldo recto puede resolver a una cursiva si aparece antes. Afecta a ambas rutas por igual; cambiarlo altera la elección de cara y es una decisión de diseño pendiente.

### 7.3 Verificación del transporte shm (2026-12-07)

- **Método.** Motor real + emisión real del anillo en Rust + shm POSIX, con un proceso consumidor de prueba que hace de terminal: parsea el flujo APC, hace `shm_open` + `mmap` de cada segmento `t=s`, calcula su hash y hace `shm_unlink`. `HEAD` 729e664 frente al árbol de trabajo. 10 pasos: frame completo ×2, cambio de color pequeño, cambio de capa, `markDirty` idéntico ×2, frame sin daño, cambio de tamaño 640x384→800x480, cambio tras el redimensionado, frame idéntico tras el redimensionado. Variantes: por defecto, `FORCE_REPAINT=1` y `VEXART_KITTY_SHM_COMPRESSION=1`.
- **Corrección.** Los bytes de cada segmento son iguales al RGBA renderizado. Los flujos de escape normalizados son idénticos entre `HEAD` y actual; en cada presentación ambos emiten `a=d`, `a=t` (`f=32,t=s,q=2`) y `a=p`. No queda ningún segmento tras ninguna corrida.
- **Dedup, igual en ambos árboles.** `shm` reenvía los frames idénticos completos (9 segmentos en 10 pasos; solo se omite el frame sin daño). `direct` omite los frames idénticos (flujos idénticos byte a byte, 126416 bytes). Esto confirma N7 con medición.
- **Único cambio en la ruta caliente de `shm`:** sondeo acotado (4 ms) en la lectura antes de la espera bloqueante. El hash xxh3 del frame y los emisores eliminados no se usan en `shm`. El motor nunca emite una capa o región sola: un frame completo por presentación (`emit_region_native` no tiene export FFI ni llamador).
- **Ghostty 1.4.0.** El arnés ejecutó los 10 pasos dentro de Ghostty y se drenó (el terminal abrió y desvinculó cada segmento); sin segmentos sobrantes. No hay OK explícito del terminal (`q=2`) ni comprobación visual de píxeles.
- **Tests.** `cargo test kitty` 71/0; `readback` 21/0; tests TS de transporte/shm 61/0 en 13 archivos.
- **No cubierto:** modo tmux/placeholder más allá de los tests existentes, SIGKILL / recolector de huérfanos, decodificación del lado del terminal.

`shm`, `HEAD` frente a actual (promedio / p95 ms de frame total; 300 frames, 60 de calentamiento, media de 3 corridas, con consumidor):

| Escena | `HEAD` | Actual |
|---|---|---|
| dashboard-800x600 | 2.20 / 2.47 | 1.37 / 1.67 |
| dashboard-1080p | 4.00 / 4.60 | 3.24 / 3.98 |
| dirty-region | 3.52 / 3.98 | 2.29 / 2.69 |
| compositor-only | 2.71 / 3.63 | 1.85 / 2.20 |
| hover-transition | 3.65 / 4.09 | 2.44 / 2.86 |
| scroll-heavy | 4.51 / 5.57 (no comparable: el de `HEAD` no hacía scroll real) | 3.64 / 4.02 |
| dashboard-1080p-animated | — | 3.55 / 4.38 |
| long-list-5000-color | — | 4.13 / 4.32 |
| long-list-5000-height | — | 16.99 / 22.35 |
| text-heavy-40 | — | 2.83 / 3.14 |

Lectura por frame emitido, `HEAD` → actual (ms): 800x600 1.33 → 0.74; 1080p 2.63 → 2.14; dirty-region 2.58 → 1.42; compositor-only 1.99 → 1.14; scroll-heavy 2.76 → 2.19.

Actual, `shm` frente a `direct` (promedio ms; `direct` es una sola corrida):

| Escena | `shm` | `direct` |
|---|---|---|
| dashboard-800x600 | 1.37 | 1.19 |
| dashboard-1080p | 3.24 | 2.76 |
| dirty-region | 2.29 | 3.43 |
| compositor-only | 1.85 | 3.05 |
| hover-transition | 2.44 | 3.45 |
| scroll-heavy | 3.64 | 4.71 |
| dashboard-1080p-animated | 3.55 | 6.55 |
| long-list-5000-color | 4.13 | 5.94 |
| long-list-5000-height | 16.99 | 20.34 |
| text-heavy-40 | 2.83 | 6.51 |

**Defecto del arnés encontrado.** `frame-breakdown --transport=shm` sin consumidor llena el anillo de 3 ranuras tras ~3 frames; los siguientes devuelven "ring full" y el costo de emisión medido es ~0. Por tanto, cualquier cifra `shm` tomada así (por ejemplo 0.54 ms a 1080p) es inválida. Las cifras `shm` de la sección 2 se tomaron con Ghostty consumiendo (200/200 frames), así que no se ven afectadas. El benchmark necesita un consumidor integrado para `shm` (ver sección 9).

## 8. Decisiones de diseño tomadas

El usuario delegó estas decisiones con una restricción: el render no debe cambiar.

- **Pipelines circle/polygon/bezier/conic:** se quedan creados al inicio (eager).
- **N9, solapar la lectura (pipeline con un frame de latencia):** no se hizo. Cambia el momento y el orden de presentación, con riesgo para la corrección de la imagen.
- **Desenfoque a menor resolución:** no se hizo. Cambia píxeles; solo se implementaron mejoras internas idénticas a nivel de píxel.
- **Teclas:** variante segura (sucio solo si un manejador la consumió).
- **Contadores de capas:** solo el paso de saturación demostrablemente equivalente.
- **T6, scissor:** solo el subconjunto idéntico byte a byte.

## 9. Pendiente / no implementado

- Bucle de hijos de Flexily sublineal (73 ms con 20 mil hijos directos).
- Dedup de frames duplicados en `shm` (N7). Confirmado con medición en 7.3: `shm` reenvía los frames idénticos completos; `direct` los omite.
- Consumidor integrado para `frame-breakdown --transport=shm` (extiende H3): sin consumidor el anillo se llena a los ~3 frames, devuelve "ring full" y el costo de emisión medido es ~0 (ver 7.3).
- Menores de Textarea, VirtualList y registro de foco (T10).
- Huecos del arnés H1, H3, H4 y H6.
- Parseo incremental de Markdown (T9).
- Caché de desenfoque de backdrop entre frames: requiere diseñar la invalidación por región; es la mayor ganancia que queda.
- Precalentado de glifos.
- Export FFI sin uso `vexart_kitty_emit_frame_shm_owned` (se conserva por el contrato FFI).
- Recorte por scissor de operaciones redondeadas o translúcidas.
- Aislar el estado de módulo que se filtra entre `compositor-path.test.ts` y `clip-scissor.test.ts` (test intermitente).
