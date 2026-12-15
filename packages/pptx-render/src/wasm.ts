import { engineInvoke } from '@seuoffice/engine-wasm'

export function renderCall<T>(name: string, args: unknown[], names: string[] = []): T {
  return engineInvoke(name, args, {
    fnPrefix: 'pptx.render.',
    undef: true,
    names,
    maxRequestBytes: 96 * 1024 * 1024,
  }) as T
}

// Some JS hosts fuse the multiply-add in trigonometric range reduction.
// Detect their rounding directly, since WASM has no host CPU identifier.
export const fusedTrig = Math.sin((9 * Math.PI) / 8) === -0.3826834323650896
