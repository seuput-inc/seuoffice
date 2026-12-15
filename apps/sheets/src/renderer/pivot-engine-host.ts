// The renderer's pivot handlers are synchronous and its wasm engine starts
// lazily, so the pivot engine (crates/xlsx-pivot) runs in the sheet-ops
// reactor here, which is embedded and starts on first use.
import { setPivotEngineHost } from '@seuoffice/xlsx-gateway/domain/pivot-wasm'
import { setGatewayHost } from '@seuoffice/xlsx-gateway/gateway/gateway-wasm'
import { sheetOps } from './sheet-ops'

export function installPivotEngineHost(): void {
  setGatewayHost((fn, json) => sheetOps<string>('gateway', { fn, json }))
  setPivotEngineHost((fn, json) => sheetOps<string>('pivot', { fn, json }))
}
