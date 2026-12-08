# Flexily vendorizado

Esta copia proviene sin cambios semánticos del repositorio upstream:

- Repository: https://github.com/beorn/flexily
- Revisión fijada: `e9a752aacef9d84d20c383443b9c89f2ad2daf4a`
- Tag reproducido: `v0.6.0`
- Tarball de comprobación: https://registry.npmjs.org/flexily/-/flexily-0.6.0.tgz
- Integridad observada en el lock antes de enlazar el workspace: `sha512-V2z9Nx+a77dicQUM5ktU6A4wSoNUbbVRocOCjXgLHIkhl/pdmrtX8MWQTwBJ3mCuB4pkniitvKW5C4tBo94XIg==`
- Licencia: MIT, conservada en `LICENSE`.

Se vendorizó el árbol completo `src/` del commit fijado, incluidos los módulos
base de layout, Node, tipos, medición de texto, entrypoint y auxiliares. El
paquete workspace y su configuración de TypeScript son los únicos metadatos
locales; las decisiones de build y resolución se verifican en G-003/G-004.
No se edita `node_modules`, no se modifica upstream y no se implementa Grid en
esta tarea.

## Cambios locales (vexart)

- `src/layout-zero.ts` `computeLayout`: eliminado el `root.resetLayoutCache()` de todo el arbol por pasada
  (la invalidacion ya la garantiza `markDirty()`); `layoutNode` marca `_hasNewLayout` en los nodos recalculados.
- `src/layout-traversal.ts` `markSubtreeLayoutSeen`: solo recorre nodos sucios (invariante: un nodo sucio
  tiene ancestros sucios) en vez de todo el arbol.
- `src/incremental.test.ts`: pruebas diferenciales incremental vs layout desde cero.
- `src/layout-zero.ts` `layoutNode`, golpe de huella (fingerprint hit): se elimino el parche
  `layout.left/top += delta` y `propagatePositionDelta` (borrado de `layout-traversal.ts`). Un golpe ahora
  restaura el resultado PROPIO del nodo (`flex.ownLeft/ownTop/ownWidth/ownHeight`, guardado al final de su
  ultima pasada completa con `recordOwnLayout`) y el padre vuelve a aplicar sus overrides de ESTA pasada.
  Razon: `layout.*` no es una cache fiel del hijo, porque el padre lo sobrescribe despues de que `layoutNode`
  retorna (estiramiento de eje cruzado, override de tamano por flex, posicion relativa). Tras un golpe, el
  override de una pasada anterior (p. ej. `round(20.5)=21` como item de columna) sobrevivia aunque ya no
  aplicara (en fila el ancho propio es `round(28)-round(7.5)=20`). La huella (availW/H, dir, absX/absY) sigue
  siendo la misma; los descendientes se reutilizan tal cual porque guardan posiciones relativas. NO relajar
  absX/absY a desplazamientos enteros (probado, rompe el redondeo de bordes estilo Yoga).
  Campos nuevos en `FlexInfo` (`types.ts`, `node-zero.ts`, `node-zero-tree.ts` reset): `ownLeft/ownTop/ownWidth/ownHeight`.
  Helpers nuevos en `layout-helpers.ts`: `recordOwnLayout(node)` / `restoreOwnLayout(node)`; todo sitio que
  ponga `flex.layoutValid = true` debe llamar a `recordOwnLayout`.
- `src/grid/grid-layout.ts`: mismos `recordOwnLayout` en los 4 sitios que fijan `layoutValid = true` y
  `restoreOwnLayout` en `cachedGridResult` (el no-op de Grid tenia el mismo problema de override del padre).
- `src/layout-zero.ts` Fase 8 (antes de posicionar hijos): el estado por linea que se lee DESPUES de recursar
  en `layoutNode(hijo)` (`_lineCrossOffsets[0]`, longitud de `_lineChildren[i]`) ahora se copia siempre
  (escalares `savedLine0*` para una linea, `savedLineLengths` para varias). Antes solo se copiaban 4 arrays
  si `numLines > 1`, y la longitud de linea de `_lineChildren` nunca: un hijo recomputado con `flex-wrap`
  propio pisaba el scratch global del padre (el gap entre items de la segunda linea desaparecia), de modo que
  el resultado dependia de que hijos se recalculaban (golpe vs fallo). Es un bug del layout desde cero, no solo
  del incremental. Se quito el import ya sin uso de `MAX_FLEX_LINES`.
- `src/types.ts`/`types/*.d.ts`: `types/` esta versionado; se actualizaron `types.d.ts`, `layout-helpers.d.ts`
  y `layout-traversal.d.ts` a mano (sin regenerar).
- `src/incremental.test.ts`: 150 semillas x 2 modos (sin/con hijos absolutos), regresiones minimas. El arnes
  ahora desactiva `left/top` al quitar `abs` (antes dejaban offsets relativos stale en el arbol vivo y
  producian ~65 falsos fallos).
- `src/node-zero-tree.ts` `insertChildNode`/`removeChildNode`: se eliminaron los bucles que ponian
  `layoutValid = false` en todos los hermanos posteriores (O(hermanos) por operacion: montaje/desmontaje
  masivo cuadratico). `layoutValid` solo lo leen la huella de `layoutNode` y `cachedGridResult`
  (`grid/grid-layout.ts`); ambas comparan ademas availW/H, dir, absX/absY, y un golpe de huella es identico a un
  fallo (resultado propio restaurado, ver arriba). Un hermano desplazado cambia absX/absY (o su avail), asi que
  no puede haber un golpe obsoleto; el padre ya queda sucio por `markDirty()` y repite su bucle de hijos.
  Cubierto por `incremental.test.ts` ("structural mutation stress", 40 semillas x 2 modos + dirigidos): romper
  la comparacion de `lastAbsY` o de `lastAvailH` en un copia de trabajo hace fallar esas pruebas.
- `src/node-zero-tree.ts` `removeChildNode`: `indexOf` sustituido por `child._siblingHint` (indice de la ultima
  insercion, verificado por identidad; si esta obsoleto se cae a `indexOf`). Campo nuevo `Node._siblingHint`
  (`node-zero.ts`, `types/node-zero.d.ts`). La API publica no cambia (`removeChild(child)`), asi que el motor se
  beneficia sin cambios; el `splice` (memmove) es inherente al array.
- `src/node-zero-tree.ts` `refreshGridDescendant`: ya no reescanea todos los hijos. Cada nodo mantiene
  `_gridChildCount` (hijos con `_gridMode || _hasGridDescendant`) y cada hijo `_gridCounted` (si esta contado en
  su padre); `_hasGridDescendant === (_gridChildCount > 0)`. Se actualiza en insert/remove/free/reset y en
  `setLayoutMode` (que ahora llama `refreshGridDescendant(this)`); la propagacion a ancestros se detiene en el
  primer nodo cuya contribucion no cambia (misma semantica que antes). Campos nuevos `_gridChildCount`,
  `_gridCounted` (`node-zero.ts`, `types/node-zero.d.ts`). `src/tree-structure.test.ts` compara el flag y los
  contadores con una recomputacion por fuerza bruta tras cada mutacion aleatoria.
- `src/incremental.test.ts`: `Spec.grid` + pruebas de estres estructural (insercion/borrado masivo por
  delante/medio/final/azar, reordenar, re-padre, contenedores grid que aparecen/desaparecen) contra arbol nuevo.
- `src/layout-zero.ts` (+ `node-zero.ts`, `layout-traversal.ts`, `types.ts`, `node-zero-tree.ts`): **pase incremental
  por hijo sucio** ("one-dirty-child pass"). Antes, un hijo sucio entre N hermanos obligaba al padre a recorrer los N
  (recolectar, lineas, posicionar, sumar, medir). Ahora:
  - `markDirty()` marca `_selfDirty` solo en el nodo sobre el que se llama y registra, en cada padre que pasa de
    limpio a sucio, el hijo en `_dirtyKids` (maximo 16; mas => `_dirtyOverflow` y pase completo). El pase del padre
    consume y vacia esa lista; `markSubtreeLayoutSeen` invalida (`fpValid=false`) los nodos sucios cuyo pase no corrio.
  - Al terminar un pase, un contenedor deja `flex.fpValid` solo si cumple TODO: una linea sin wrap, `flex-start`,
    direccion no inversa (ni RTL en fila), sin baseline, `alignContent` flex-start/stretch/space-between, tamano
    principal y cruzado definidos y sin shrink-wrap cruzado, ningun hijo con grow/shrink ni margen auto principal,
    todos los hijos relativos (ninguno absoluto/oculto), sin Grid dentro, gap entero y todos los hijos `shiftSafe`.
  - Con `fpValid`, sin cambio propio (`!_selfDirty`) y con la misma huella (availW/H, dir, absX/absY),
    `prepareIncrementalChildren` rehace solo el registro Fase 5 de los hijos sucios (`collectFlexItem`, extraido del
    bucle) y la Fase 8 posiciona solo esos hijos desde `flex.mainPosStart`; los hermanos siguientes se desplazan
    `shiftSiblings` por el cambio de extension (`layout.top/left`, `lastAbs*`, `mainPosStart`). Fase 9 usa `fpUsedMain`
    actualizado por deltas. Si el delta no es entero se rehace el nodo con un pase completo.
  - `shiftSafe` (por hijo) = su subarbol es invariante a desplazamientos enteros de absX/absY (`intSafe`), todos los
    argumentos de redondeo absolutos del padre son enteros (round(x+k)=round(x)+k exacto, sumas de posicion exactas),
    y no es una hoja de medida cuyo espacio disponible dependa de `mainPos`. `intSafe` se calcula al final de cada
    pase completo (hojas/oculto: true; Grid y nodos con hijos absolutos o Fase 9b/9c: false).
  - Fase 7a: la estimacion de tamano cruzado por linea (`measureNode` recursivo de cada hijo) se omite cuando no
    puede leerse (una linea, sin wrap-reverse, `alignContent` flex-start/stretch/space-between, sin Grid dentro).
    Era computo muerto O(descendientes) en cada pase de un contenedor. Fase 9: el escaneo del maximo cruzado solo
    corre si hay shrink-wrap cruzado; Fase 11 se omite si todos los hijos son relativos.
  - Campos nuevos: `FlexInfo.fpValid/fpUsedMain/fpUnsafe/fpAbsUnsafe/mainPosStart/usedMain/shiftSafe/absSafe/intSafe`,
    `Node._selfDirty/_dirtyKids/_dirtyKidCount/_dirtyOverflow`, contador `layoutIncrementalPasses` (`layout-stats.ts`);
    `restoreGridState` y `resetNode` los reinician; `types/*.d.ts` actualizados a mano.
  - `src/fast-path.test.ts`: diferencial aleatorio (semilla fija, ~2100 arboles x 8-20 rondas, 1-3 mutaciones por
    ronda) contra un arbol nuevo, con wrap, grow/shrink, todos los justify, align-content, gaps, inversas, baseline,
    porcentajes, min/max, basis, margenes auto, hijos absolutos/ocultos, fracciones, RTL; cubre tambien el caso
    "contenedor raiz de tamano auto". Probado por mutacion (ver abajo en el informe): romper el desplazamiento, el
    gate de flex, el de align-content, la integridad o la suma `usedMain` hace fallar el test.
- `src/layout-zero.ts` (`computeLayout`, `layoutNode`) + `src/node-zero.ts` + `src/node-zero-tree.ts`: **sello de pase de
  layout** `Node._calcGen` (lectura `getCalcGen()`; `types/node-zero.d.ts` a mano). `computeLayout` incrementa un contador de
  modulo (`calcGenCounter`, estrictamente creciente, tambien en pases reentrantes desde `measureFunc`) y `layoutNode` copia su
  valor en el nodo cada vez que lo RECALCULA: despues del golpe de huella (no en el golpe) y en la salida `display:none`.
  Un desplazamiento rigido por un padre (`shiftSiblings` del pase incremental) no lo toca. Invariante que consume el motor:
  un nodo con el mismo sello que cuando se registro no se recalculo, asi que su subarbol es identico en relativo a el, y solo
  puede haber cambiado su colocacion propia. `resetNode` lo pone a 0. Todo sitio nuevo que recalcule un nodo fuera de
  `layoutNode` debe sellarlo tambien. Sin cambio de resultados de layout (solo escribe un campo).
Estos son los puntos a re-aplicar tras actualizar upstream.
