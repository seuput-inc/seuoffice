import { engineInvoke } from '@seuoffice/engine-wasm'

export const MAX_OPERATION_BYTES = 64 * 1024 * 1024

export function call<T>(name: string, args: readonly unknown[], names: readonly string[] = []): T {
  return engineInvoke(name, args, {
    fnPrefix: 'pptx.ops.',
    undef: true,
    names,
    maxRequestBytes: MAX_OPERATION_BYTES,
  }) as T
}
