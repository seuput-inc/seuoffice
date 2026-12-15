/// Synchronous part operations run in office-wasm, or in the renderer's
/// sheet-ops reactor before the office engine is available.
import { engineInvoke } from '@seuoffice/engine-wasm'
import { callPivotEngine } from '../domain/pivot-wasm'

type GatewayHost = (name: string, request: string) => string
const engineHost: GatewayHost = (name, request) =>
  engineInvoke('gateway', [name, request], { fnPrefix: 'xlsxSave.' }) as string
let host = engineHost

export function setGatewayHost(next: GatewayHost | null): void {
  host = next ?? engineHost
}

export function callGateway<T>(
  name: string,
  args: readonly unknown[],
  ErrorType: new (message: string) => Error = Error,
): T {
  try {
    if (name.startsWith('imports.')) return callPivotEngine(name, args) as T
    const request = JSON.stringify(args)
    if (request.length > 64 * 1024 * 1024) throw new Error('Workbook request too large.')
    return JSON.parse(host(name, request)) as T
  } catch (error) {
    throw new ErrorType(error instanceof Error ? error.message : String(error))
  }
}
