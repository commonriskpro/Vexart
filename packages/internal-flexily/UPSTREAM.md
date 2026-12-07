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
Estos son los puntos a re-aplicar tras actualizar upstream.
