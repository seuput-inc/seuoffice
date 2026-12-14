/// The xlsx save planner is Rust (crates/xlsx-save-planner), the same code the
/// desktop shell runs natively. This file is its JavaScript boundary: it hands
/// the resolved save to the wasm engine (crates/office-wasm, `xlsxSave.plan`)
/// and answers the engine's reads from an `EntrySource`.
///
/// An `EntrySource` reads asynchronously and the engine cannot wait. The
/// engine's reader (callback slot 1) answers from what has been fetched; a
/// read not fetched yet is a miss, the engine replies `{ need }`, and the
/// planner runs again once those are fetched. Planning is deterministic, so
/// the pass that misses nothing is the plan. The parts every plan reads are
/// fetched before the first pass.
import { engineInvoke, engineReady } from '@seuoffice/engine-wasm'
import { getSystemShortDate } from '../shared/short-date'
import type { EntrySource, MutationPlan } from './xlsx-gateway'
import { planRefusal } from './xlsx-save-errors'

/// The callback slot the engine asks the reader on (`READER_SLOT`).
const READER_SLOT = 1

type Fetched =
  | { readonly op: 'read' | 'canPatch'; readonly path: string }
  | { readonly op: 'contains'; readonly path: string; readonly needle: string }

type Query =
  | Fetched
  | { readonly op: 'release'; readonly path: string }
  | { readonly op: 'localMonth'; readonly ms: number }

interface WirePlan {
  readonly replaced: readonly (readonly [string, Uint8Array])[]
  readonly added: readonly (readonly [string, Uint8Array])[]
  readonly addedBinary: readonly (readonly [string, Uint8Array])[]
  readonly removedEntries: readonly string[]
  readonly addedEntries: readonly string[]
  readonly touchedEntries: readonly string[]
}

type Reply =
  | { readonly need: readonly Fetched[] }
  | { readonly plan: WirePlan }
  | { readonly refused: { readonly stage: string; readonly message: string } }

/// Parts nearly every plan reads first: fetched together before the first pass.
const ALWAYS_READ = ['xl/workbook.xml', 'xl/_rels/workbook.xml.rels', '[Content_Types].xml']

/// ignoreBOM: a part that starts with a byte order mark keeps it
const decoder = new TextDecoder('utf-8', { ignoreBOM: true })

function keyOf(query: Fetched): string {
  return query.op === 'contains'
    ? `contains\0${query.path}\0${query.needle}`
    : `${query.op}\0${query.path}`
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/// Plans `request` (the fields of a resolved workbook save) over `source`.
export async function planWorkbookSave(
  source: EntrySource,
  request: Readonly<Record<string, unknown>>,
): Promise<MutationPlan> {
  if (!engineReady()) {
    throw new Error(
      'the xlsx save planner runs in the wasm engine, which is not started: ' +
        'start it (initEngineSync or initEngine of @seuoffice/engine-wasm) before saving',
    )
  }
  const paths = [...(await source.paths())]
  const answers = new Map<string, string>()
  // what the source threw, by message: the plan rethrows the source's own error
  const thrown = new Map<string, unknown>()

  const fetch = async (query: Fetched): Promise<void> => {
    const key = keyOf(query)
    if (answers.has(key)) return
    let answer: string
    try {
      if (query.op === 'read') {
        answer = `T${await source.readText(query.path)}`
      } else if (query.op === 'canPatch') {
        answer = source.canPatch === undefined || (await source.canPatch(query.path)) ? '1' : '0'
      } else if (query.op !== 'contains') {
        throw new Error(`xlsx save planner: unknown read ${String(query.op)}`)
      } else if (source.containsText === undefined) {
        throw new Error(`Cannot scan ${query.path} for references.`)
      } else {
        answer = (await source.containsText(query.path, query.needle)) ? '1' : '0'
      }
    } catch (error) {
      thrown.set(messageOf(error), error)
      answer = `E${messageOf(error)}`
    }
    answers.set(key, answer)
  }

  const reader = (input: string): string => {
    const query = JSON.parse(input) as Query
    switch (query.op) {
      case 'release':
        // the answer stays: a later pass reads the part again from it
        source.releaseText?.(query.path)
        return ''
      case 'localMonth': {
        const date = new Date(query.ms)
        return Number.isNaN(date.getTime()) ? '' : `${date.getFullYear()},${date.getMonth() + 1}`
      }
      case 'canPatch':
        // a source without canPatch patches everything: no need to fetch
        if (source.canPatch === undefined) return '1'
        return answers.get(keyOf(query)) ?? '?'
      default:
        return answers.get(keyOf(query)) ?? '?'
    }
  }

  // One read at a time, as the TypeScript planner read: a source may extract
  // every entry into one shared slot (the web engine's /save).
  const fetchAll = async (queries: readonly Fetched[]): Promise<void> => {
    for (const query of queries) await fetch(query)
  }
  const present = new Set(paths)
  await fetchAll(
    ALWAYS_READ.filter((path) => present.has(path)).map((path) => ({ op: 'read', path })),
  )
  const shortDatePattern = getSystemShortDate()
  for (;;) {
    let reply: Reply
    try {
      reply = engineInvoke('xlsxSave.plan', [request, { paths, shortDatePattern }], {
        extraCallbacks: { [READER_SLOT]: reader },
      }) as Reply
    } catch (error) {
      throw thrown.get(messageOf(error)) ?? error
    }
    if ('plan' in reply) return planOf(reply.plan)
    if ('refused' in reply) {
      const { stage, message } = reply.refused
      // a refusal that is what the source threw is the source's own error
      throw thrown.get(message) ?? planRefusal(stage, message, request)
    }
    const fresh = reply.need.filter((query) => !answers.has(keyOf(query)))
    if (fresh.length === 0) {
      throw new Error('xlsx save planner: the engine asked again for what it was given')
    }
    await fetchAll(fresh)
  }
}

function planOf(wire: WirePlan): MutationPlan {
  const texts = (entries: WirePlan['replaced']): Map<string, string> =>
    new Map(entries.map(([path, bytes]) => [path, decoder.decode(bytes)]))
  return {
    replaced: texts(wire.replaced),
    added: texts(wire.added),
    addedBinary: new Map(wire.addedBinary.map(([path, bytes]) => [path, bytes.slice()])),
    removedEntries: wire.removedEntries,
    addedEntries: wire.addedEntries,
    touchedEntries: wire.touchedEntries,
  }
}
