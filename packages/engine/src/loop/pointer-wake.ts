/**
 * pointer-wake.ts — internal switch for the pointer-move wake policy.
 *
 * The default policy wakes a frame for a pointer move only when the move can
 * change something observable (see feedPointer in loop.ts). `legacy` restores
 * the previous behaviour (wake whenever any pointer-reactive node exists) so
 * differential tests can compare both policies. Not exported publicly.
 */

export const pointerWakePolicy: { legacy: boolean } = { legacy: false }

/** @internal */
export function setLegacyPointerWake(value: boolean) {
  pointerWakePolicy.legacy = value
}
