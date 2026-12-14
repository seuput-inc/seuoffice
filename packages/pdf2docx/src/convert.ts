import { engineInvoke } from '../../engine-wasm/src/index'

// Send large models as UTF-8 and keep media out of the JSON tree.
export function convert<T>(name: string, ...args: unknown[]): T {
  const reply = engineInvoke(
    'pdfConvert.' + name,
    args.map((arg) => (arg instanceof Uint8Array ? arg : JSON.stringify(arg))),
  )
  return reply as T
}
