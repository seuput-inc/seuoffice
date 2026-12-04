import { LifecycleStages } from '@univerjs/core'

/** The part of the runtime the wait reads: Univer's lifecycle stage and its change event */
export interface LifecycleSource {
  readonly univerAPI: {
    getCurrentLifecycleStage(): LifecycleStages
    addEvent(event: string, callback: (params: unknown) => void): { dispose(): void }
    readonly Event: { readonly LifeCycleChanged: string }
  }
}

/** A runtime that never renders (torn down while booting) must not hold an open forever */
export const GRID_READY_TIMEOUT_MS = 5_000

/**
 * How a wait for the grid ended: it rendered and takes input, or the wait gave up on a runtime
 * that has not rendered, whose grid must not be focused nor said to be ready.
 */
export type GridReadiness = 'rendered' | 'timed_out'

/**
 * Resolves once the grid takes input, or once the wait gives up. Univer reaches its Rendered
 * stage 300 ms after it boots, and only then attaches the canvas's pointer handling, the cell
 * editor and the defined-names service. A small workbook opened at boot (the web page) is fully
 * loaded before that: a click then selected nothing, the editor took focus on A1 a moment later
 * and the typing that followed overwrote A1, and the name box threw a missing-dependency error.
 * Resolves a task after the stage, so the stage's own subscribers (the plugin hooks) have run.
 */
export function whenGridTakesInput(
  runtime: LifecycleSource,
  timeoutMs = GRID_READY_TIMEOUT_MS,
): Promise<GridReadiness> {
  const api = runtime.univerAPI
  if (api.getCurrentLifecycleStage() >= LifecycleStages.Rendered) {
    return Promise.resolve('rendered')
  }
  return new Promise((resolve) => {
    let done = false
    const finish = (readiness: GridReadiness): void => {
      if (done) return
      done = true
      clearTimeout(timer)
      // a task later: the event may replay the current stage before addEvent returns
      setTimeout(() => {
        subscription.dispose()
        resolve(readiness)
      }, 0)
    }
    const timer = setTimeout(() => finish('timed_out'), timeoutMs)
    const subscription = api.addEvent(api.Event.LifeCycleChanged, (params) => {
      const { stage } = params as { stage: LifecycleStages }
      if (stage >= LifecycleStages.Rendered) finish('rendered')
    })
  })
}
