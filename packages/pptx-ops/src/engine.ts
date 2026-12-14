import { engineInvoke } from '@seuoffice/engine-wasm'

export function call<T>(name: string, args: readonly unknown[], names?: readonly string[]): T {
  return engineInvoke(name, args, { fnPrefix: 'pptx.ops.', undef: true, names }) as T
}
