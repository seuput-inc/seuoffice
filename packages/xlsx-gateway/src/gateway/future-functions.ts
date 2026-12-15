import { callGateway } from './gateway-wasm'
/// Excel stores post-2007 function names in file formulas behind an
/// `_xlfn.` marker (worksheet-scope dynamic-array functions behind
/// `_xlfn._xlws.`) and shows the plain name in the UI. The sidecar strips
/// the markers on read; this restores them when a formula is serialized
/// back into sheet XML — without the marker Excel repairs the call to
/// #NAME?.

/// Functions Excel 2007 does not know, keyed by the marker they need.
export function spillsDynamicArray(formula: string): boolean {
  return callGateway('spills', [formula])
}

/// Prefixes future-function calls with their storage markers, outside
/// string literals. Marked calls store the canonical uppercase name.
export function withFutureFunctionMarkers(formula: string): string {
  return callGateway('markers', [formula])
}
