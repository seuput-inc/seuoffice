/// The pivot engine is Rust (crates/xlsx-pivot). This file is its JavaScript
/// boundary: every pivot-*.ts export that computes hands its arguments to
/// `call(fn, request)` of that crate as JSON text and reads the reply back.
///
/// Two hosts run the crate. The wasm engine (crates/office-wasm,
/// `xlsxPivot.call`) is the default: Electron main, the CLI, Node tools and
/// the tests start it before any pivot code runs. The sheets renderer, whose
/// pivot handlers are synchronous and whose wasm engine starts lazily, links
/// the same crate into its small `sheet-ops` reactor and registers it with
/// `setPivotEngineHost` at start-up.
///
/// JSON has no `undefined`, NaN, infinity or -0: an `undefined` array element
/// crosses as `{"$u":1}` and those numbers as `{"$num":"NaN"}` (`"Infinity"`,
/// `"-Infinity"`, `"-0"`), both ways. A date text that names its zone asks the
/// host for the local month of that instant (`{ need }`): the call runs again
/// with the answers, so local time stays the host's, as it was in TypeScript.
import { engineInvoke } from '@seuoffice/engine-wasm'
import { assertWasmRequestSize } from '../shared/wasm-request'

/// Runs `call(fn, request)` of crates/xlsx-pivot and answers its reply text.
export type PivotEngineHost = (fn: string, request: string) => string

const wasmEngine: PivotEngineHost = (fn, request) =>
  engineInvoke('call', [fn, request], { fnPrefix: 'xlsxPivot.' }) as string

let host: PivotEngineHost = wasmEngine

/// Where the pivot engine runs in this process; null (and the default) is the wasm engine.
export function setPivotEngineHost(next: PivotEngineHost | null): void {
  host = next ?? wasmEngine
}

/// A pivot refresh the recorded layout cannot take (pivot-engine).
export class PivotRefreshError extends Error {}

/// A calculated-field formula that does not parse (pivot-formula).
export class PivotFormulaError extends Error {}

export type PivotLayoutErrorCode =
  | 'sourceNeedsRows'
  | 'sourceRowLimit'
  | 'sourceColLimit'
  | 'headerBlank'
  | 'headerDuplicate'
  | 'fieldNotHeader'
  | 'calcFieldNameClash'
  | 'calcFieldNameDuplicate'
  | 'valueFilterFieldMissing'
  | 'tooManyRowItems'
  | 'tooManyColItems'
  | 'tooManyColLines'
  | 'tooManyRowLines'
  | 'needsValues'
  | 'pageItemMissing'
  | 'baseFieldMissing'
  | 'baseFieldNotAxis'
  | 'baseItemMissing'

/// A pivot the layout builder refuses (pivot-layout): the code and the values
/// of its message, for the app to word it in the user's language.
export class PivotLayoutError extends Error {
  constructor(
    readonly code: PivotLayoutErrorCode,
    readonly params: Record<string, string | number>,
    message: string,
  ) {
    super(message)
    this.name = 'PivotLayoutError'
  }
}

interface WireError {
  readonly kind: 'refresh' | 'formula' | 'layout' | 'range' | 'type' | 'error'
  readonly message: string
  readonly code?: PivotLayoutErrorCode
  readonly params?: Record<string, string | number>
}

type Reply =
  { readonly ok: unknown } | { readonly need: readonly number[] } | { readonly error: WireError }

function spelled(value: number): string | null {
  if (Number.isNaN(value)) return 'NaN'
  if (value === Infinity) return 'Infinity'
  if (value === -Infinity) return '-Infinity'
  if (Object.is(value, -0)) return '-0'
  return null
}

function replacer(this: unknown, _key: string, value: unknown): unknown {
  if (typeof value === 'number') {
    const spelling = spelled(value)
    return spelling === null ? value : { $num: spelling }
  }
  // an undefined property is left out; an undefined element keeps its place
  if (value === undefined && Array.isArray(this)) return { $u: 1 }
  return value
}

function reviver(_key: string, value: unknown): unknown {
  if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
    const spelling = (value as { $num?: unknown }).$num
    if (typeof spelling === 'string' && Object.keys(value).length === 1) return Number(spelling)
  }
  return value
}

function thrown(error: WireError): Error {
  switch (error.kind) {
    case 'refresh':
      return new PivotRefreshError(error.message)
    case 'formula':
      return new PivotFormulaError(error.message)
    case 'layout':
      return new PivotLayoutError(error.code!, error.params ?? {}, error.message)
    case 'range':
      return new RangeError(error.message)
    case 'error':
      return new Error(error.message)
    case 'type':
      return new TypeError(error.message)
  }
}

/// The local year and month of instants, answered for the engine.
type Months = [number, number, number][]

/// `fn(...args)` of the pivot engine.
export function callPivotEngine(fn: string, args: readonly unknown[]): unknown {
  const months: Months = []
  for (;;) {
    const payload = JSON.stringify([args, months], replacer)
    assertWasmRequestSize(payload)
    const reply = JSON.parse(host(fn, payload), reviver) as Reply
    if ('ok' in reply) return reply.ok
    if ('error' in reply) throw thrown(reply.error)
    const asked = new Set(months.map(([ms]) => ms))
    if (reply.need.every((ms) => asked.has(ms))) {
      throw new Error(`${fn}: the pivot engine asked again for months it was given`)
    }
    for (const ms of reply.need) {
      const date = new Date(ms)
      months.push([ms, date.getFullYear(), date.getMonth() + 1])
    }
  }
}
