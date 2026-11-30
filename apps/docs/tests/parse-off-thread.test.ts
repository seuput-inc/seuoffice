import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { parseDocx, readSections, saveDocx } from '@seuoffice/docx-engine'
import { parseDocxOffThread } from '../src/renderer/parse-off-thread'
import { blocksToPmDoc, pmDocOptions, pmDocToSavePlan } from '../src/renderer/editor/convert'

const fixture = () =>
  new Uint8Array(readFileSync(join(__dirname, 'pagination-corpus/docx/kitchen-sink.docx')))

describe('parse off the UI thread', () => {
  it('falls back to the inline parser where Worker is unavailable', async () => {
    expect(typeof Worker).toBe('undefined')
    const parsed = await parseDocxOffThread(fixture())
    expect(parsed.blocks.length).toBeGreaterThan(10)
  })

  it('the worker handoff (structured clone + transferred buffers) keeps the model usable', async () => {
    const bytes = fixture()
    const byteLength = bytes.byteLength
    const parsed = await parseDocx(bytes)
    // what the worker posts back: a clone with the source bytes and font buffers moved
    const clone = structuredClone(parsed, {
      transfer: [
        parsed.internal.originalBytes.buffer as ArrayBuffer,
        ...(parsed.embeddedFonts ?? []).map((f) => f.data.buffer as ArrayBuffer),
      ],
    })
    // the source bytes travelled with the clone (the caller's view is detached)
    expect(clone.internal.originalBytes.byteLength).toBe(byteLength)
    expect(bytes.byteLength).toBe(0)
    expect(clone.styles instanceof Map).toBe(true)
    const pm = blocksToPmDoc(clone.blocks, readSections(clone), pmDocOptions(clone))
    expect(pm.content?.length ?? 0).toBeGreaterThan(10)
    const plan = pmDocToSavePlan(pm, clone.blocks)
    const saved = await saveDocx(clone, plan.saveBlocks, {})
    // jsdom hands structuredClone results back from another realm; a real Worker
    // message lands in the page's own — re-wrap so JSZip's type check sees ours
    const reparsed = await parseDocx(new Uint8Array(saved))
    expect(reparsed.blocks.length).toBe(parsed.blocks.length)
    expect(reparsed.blocks.map((b) => b.docxIndex)).toEqual(parsed.blocks.map((b) => b.docxIndex))
  })

  it('posts an init message carrying the compiled WebAssembly.Module and falls back if cloning throws', async () => {
    const fakeModule = new WebAssembly.Module(
      new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
    )
    const sent: unknown[] = []
    let rejectFirstModuleClone = false
    class FakeWorker {
      onmessage: ((e: MessageEvent) => void) | null = null
      onerror: (() => void) | null = null
      postMessage(msg: unknown) {
        if (
          rejectFirstModuleClone &&
          msg &&
          typeof msg === 'object' &&
          'wasmModule' in msg &&
          msg.wasmModule
        ) {
          rejectFirstModuleClone = false
          throw new DOMException('DataCloneError')
        }
        sent.push(msg)
        if (msg && typeof msg === 'object' && 'id' in msg && 'bytes' in msg) {
          const req = msg as { id: number; bytes: ArrayBuffer }
          queueMicrotask(() => {
            this.onmessage?.({
              data: { id: req.id, ok: true, parsed: { stub: true } },
            } as MessageEvent)
          })
        }
      }
      terminate() {}
    }

    vi.resetModules()
    vi.doMock('@seuoffice/docx-engine/init', () => ({
      docxEngineModule: () => fakeModule,
    }))
    const prevWorker = globalThis.Worker
    ;(globalThis as unknown as { Worker: unknown }).Worker = FakeWorker
    try {
      const mod = await import('../src/renderer/parse-off-thread')
      const first = await mod.parseDocxOffThread(new Uint8Array([1, 2, 3]))
      expect(first).toEqual({ stub: true })
      expect(sent[0]).toEqual({ type: 'init', wasmModule: fakeModule })

      // Verify fallback when structured-cloning WebAssembly.Module throws DataCloneError
      sent.length = 0
      rejectFirstModuleClone = true
      vi.resetModules()
      vi.doMock('@seuoffice/docx-engine/init', () => ({
        docxEngineModule: () => fakeModule,
      }))
      const mod2 = await import('../src/renderer/parse-off-thread')
      const second = await mod2.parseDocxOffThread(new Uint8Array([4, 5]))
      expect(second).toEqual({ stub: true })
      expect(sent[0]).toEqual({ type: 'init' })
    } finally {
      ;(globalThis as unknown as { Worker: unknown }).Worker = prevWorker
      vi.doUnmock('@seuoffice/docx-engine/init')
      vi.resetModules()
    }
  })
})
