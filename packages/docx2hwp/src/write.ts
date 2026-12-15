/**
 * The Hangul plan into engine calls on a borrowed document. Text and format
 * failures throw (an unformatted paragraph would be a silent loss); an
 * object the engine refuses (a picture, a note, a table) is reported and the
 * rest of the document is still written.
 */
import type { HwpDocument } from '@rhwp/core'
import { opsOf, ParagraphCursor, type Place, type PlaceOps, type Shaping } from './cursor'
import { invokeConverter } from './lower'
import { call, callNumber, EngineCallError } from './engine'
import type { LossFeature, LossLedger } from './losses'
import type {
  HwpPlan,
  Para as ModelPara,
  ParaShape,
  Inline as ModelInline,
  Table as ModelTable,
  Cell as ModelCell,
} from './model'

const SECTION = 0

// Rust supplies final engine properties. Only IDs obtained from the live
// document are still unresolved when these payloads cross the WASM boundary.
type Properties = Record<string, unknown>
type CharShape = Properties & { faces: string[] }
type Inline =
  | Exclude<ModelInline, { kind: 'text' | 'field' }>
  | {
      kind: 'text'
      text: string
      chars: CharShape
    }
  | { kind: 'field'; field: 'page' | 'pageCount'; chars: CharShape }
type Para = Pick<ModelPara, 'kind' | 'style'> & {
  shape: Pick<ParaShape, 'list'>
  format: Properties
  inlines: Inline[]
}
type Table = Pick<ModelTable, 'kind' | 'repeatHeader'> & {
  html: string
  format: Properties
  cells: Cell[]
}
type Cell = Pick<ModelCell, 'row' | 'col'> & { body: Story; properties: Properties }
type Block = Para | Table
type Story = readonly Block[]
export type EnginePlan = Omit<HwpPlan, 'body' | 'header' | 'footer'> & {
  body: Story
  header: Story | null
  footer: Story | null
}

/** document-wide tables the writer fills lazily: one engine id per font, list and style */
class WriteContext {
  private readonly fonts = new Map<string, number>()
  private readonly numberings = new Map<string, number>()
  private readonly bullets = new Map<string, number>()
  private readonly styles: Map<string, number>

  constructor(
    readonly doc: HwpDocument,
    readonly plan: EnginePlan,
    readonly ledger: LossLedger,
  ) {
    const list = call<Array<{ id: number; name: string }>>('styles', () => doc.getStyleList())
    this.styles = new Map(list.map((s) => [s.name, s.id]))
  }

  styleId(style: Para['style']): number {
    const name = style.kind === 'outline' ? `개요 ${style.level}` : '바탕글'
    return this.styles.get(name) ?? this.styles.get('바탕글') ?? 0
  }

  fontId(slot: number, face: string): number {
    const key = `${slot}\u0000${face}`
    let id = this.fonts.get(key)
    if (id === undefined) {
      id = callNumber('font', () => this.doc.findOrCreateFontIdForLang(slot, face))
      this.fonts.set(key, id)
    }
    return id
  }

  listIds(list: NonNullable<ParaShape['list']>): { headType: 'Number' | 'Bullet'; id: number } {
    if (list.kind === 'bullet') {
      let id = this.bullets.get(list.char)
      if (id === undefined) {
        id = callNumber('bullet', () => this.doc.ensureDefaultBullet(list.char))
        this.bullets.set(list.char, id)
      }
      return { headType: 'Bullet', id }
    }
    let id = this.numberings.get(list.numbering)
    if (id === undefined) {
      const plan = this.plan.numberings.get(list.numbering)!
      const json = JSON.stringify({
        levelFormats: plan.levelFormats,
        numberFormats: plan.numberFormats,
        startNumber: plan.start,
      })
      id = callNumber('numbering', () => this.doc.createNumbering(json))
      this.numberings.set(list.numbering, id)
    }
    return { headType: 'Number', id }
  }
}

// Keep image payloads on the host when asking Rust for the final rhwp properties.
function prepare(source: HwpPlan): EnginePlan {
  const pictures: Uint8Array[] = []
  const json = JSON.stringify(
    { prepare: { body: source.body, header: source.header, footer: source.footer } },
    (_key, value: unknown) => (value instanceof Uint8Array ? pictures.push(value) - 1 : value),
  )
  const stories = JSON.parse(
    new TextDecoder().decode(invokeConverter(json)),
    (key, value: unknown) =>
      key === 'bytes' && typeof value === 'number' ? pictures[value] : value,
  ) as Pick<EnginePlan, 'body' | 'header' | 'footer'>
  return { ...source, ...stories }
}

export function writePlan(doc: HwpDocument, source: HwpPlan, ledger: LossLedger): void {
  writePrepared(doc, prepare(source), ledger)
}

export function writePrepared(doc: HwpDocument, plan: EnginePlan, ledger: LossLedger): void {
  const cx = new WriteContext(doc, plan, ledger)
  writePage(cx)
  writeBody(cx, plan.body)
  for (const [header, story] of [
    [true, plan.header],
    [false, plan.footer],
  ] as const) {
    if (!story) continue
    call('header or footer', () => doc.createHeaderFooter(SECTION, header, 0))
    writeStory(cx, opsOf(doc, { kind: 'hf', sec: SECTION, header }), story, null)
  }
}

function writePage(cx: WriteContext): void {
  const current = call<Record<string, unknown>>('page', () => cx.doc.getPageDef(SECTION))
  const { page } = cx.plan
  const json = JSON.stringify({ ...current, ...page })
  call('page setup', () => cx.doc.setPageDef(SECTION, json))
}

/** the body in one section: tables nested in its cells are built in it and moved */
function writeBody(cx: WriteContext, body: Story): void {
  const cursor = new ParagraphCursor(opsOf(cx.doc, { kind: 'body', sec: SECTION }))
  for (const block of body) writeBlock(cx, cursor, block, cursor)
  cursor.close()
}

/** `body` is where tables are built: null in a header or footer, which holds none */
function writeStory(
  cx: WriteContext,
  ops: PlaceOps,
  story: Story,
  body: ParagraphCursor | null,
): void {
  const cursor = new ParagraphCursor(ops)
  for (const block of story) writeBlock(cx, cursor, block, body)
  cursor.close()
}

function writeBlock(
  cx: WriteContext,
  cursor: ParagraphCursor,
  block: Block,
  body: ParagraphCursor | null,
): void {
  if (block.kind === 'para') {
    writePara(cx, cursor.ops, cursor.start(paraShaping(cx, block)), block)
  } else if (!body) {
    cx.ledger.note('table', `${placeKey(cursor.ops.place)}/p${cursor.ops.count() - 1}`)
  } else if (cursor === body) {
    const { p, control } = buildTable(cx, body, block)
    if (control === null) cx.ledger.note('table', `${placeKey(body.ops.place)}/p${p}`)
  } else {
    writeCellTable(cx, cursor, block, body)
  }
}

function paraShaping(cx: WriteContext, para: Para): Shaping {
  return shapingOf(cx.styleId(para.style), paraJson(cx, para))
}

/** a table sits in a body paragraph, whatever style the paragraph before it had */
function tableShaping(cx: WriteContext, table: Table): Shaping {
  return shapingOf(cx.styleId({ kind: 'body' }), JSON.stringify(table.format))
}

function shapingOf(styleId: number, json: string): Shaping {
  return {
    key: `${styleId}|${json}`,
    apply: (ops, p) => {
      // a style sets the paragraph shape too: the shape goes on after it
      ops.applyStyle?.(p, styleId)
      ops.applyPara(p, json)
    },
  }
}

function writePara(cx: WriteContext, ops: PlaceOps, p: number, para: Para): void {
  let run: Array<{ text: string; chars: CharShape }> = []
  const flush = () => {
    if (run.length === 0) return
    const pieces = run
    run = []
    let at = ops.length(p)
    // one insert per stretch: every insert re-lays the paragraph out
    ops.insertText(p, at, pieces.map((piece) => piece.text).join(''))
    for (const piece of pieces) {
      const end = at + codePoints(piece.text)
      ops.applyChars?.(p, at, end, charJson(cx, piece.chars))
      at = end
    }
  }
  for (const inline of para.inlines) {
    if (inline.kind === 'text') {
      run.push(inline)
      continue
    }
    flush()
    writeObject(cx, ops, p, inline)
  }
  flush()
}

function writeObject(
  cx: WriteContext,
  ops: PlaceOps,
  p: number,
  inline: Exclude<Inline, { kind: 'text' }>,
): void {
  const where = `${placeKey(ops.place)}/p${p}`
  switch (inline.kind) {
    case 'field': {
      if (!ops.insertField) return cx.ledger.note('field', where)
      const at = ops.length(p)
      ops.insertField(p, at, inline.field)
      ops.applyChars?.(p, at, ops.length(p), charJson(cx, inline.chars))
      return
    }
    case 'picture':
      return refusable(cx, ops.place.kind === 'hf' ? 'header_content' : 'picture', where, () => {
        if (!ops.insertPicture) throw new EngineCallError('picture', 'not in this place')
        ops.insertPicture(p, ops.length(p), inline.picture)
      })
    case 'note':
      return refusable(cx, 'note', where, () => {
        if (!ops.insertNote) throw new EngineCallError('note', 'not in this place')
        const control = ops.insertNote(p, ops.length(p), inline.note)
        writeNote(cx.doc, ops.place.sec, p, control, inline.paras)
      })
    case 'pageBreak':
      // lowering turns page breaks into paragraphs that start a page
      return
  }
}

/** an engine refusal of one object is reported; the document goes on */
function refusable(cx: WriteContext, feature: LossFeature, where: string, write: () => void): void {
  if (refused(write)) cx.ledger.note(feature, where)
}

/**
 * Note text goes after the note's own number. A note holds only text, so its
 * paragraphs can be split at their ends.
 */
function writeNote(
  doc: HwpDocument,
  sec: number,
  para: number,
  control: number,
  paras: readonly string[],
): void {
  // a fresh note's only paragraph holds its number: the text starts after it
  const lengthOf = (i: number) =>
    codePoints(
      call<{ texts: string[] }>('note', () => doc.getFootnoteInfo(sec, para, control)).texts[i] ??
        '',
    )
  paras.forEach((text, i) => {
    if (i > 0) {
      const at = lengthOf(i - 1)
      call('note paragraph', () => doc.splitParagraphInFootnote(sec, para, control, i - 1, at))
    }
    if (!text) return
    const at = lengthOf(i)
    call('note text', () => doc.insertTextInFootnote(sec, para, control, i, at, text))
  })
}

// ---------------------------------------------------------------- tables

/**
 * Builds the table in a new body paragraph. The frame comes from the
 * engine's HTML paste: spans, widths, row heights and borders, with empty
 * cells. Cell content then goes through the same paragraph writer as
 * everything else, and fills are set per cell so the table itself carries
 * none. `control` is null when the engine refused the paste.
 */
function buildTable(
  cx: WriteContext,
  body: ParagraphCursor,
  table: Table,
): { p: number; control: number | null } {
  const doc = cx.doc
  const ops = body.ops
  const sec = ops.place.sec
  const p = body.start(tableShaping(cx, table))
  // the paragraph may already hold controls (a section's own, at its start)
  const control = (JSON.parse(doc.getControlTextPositions(sec, p)) as unknown[]).length
  if (refused(() => call('table', () => doc.pasteHtml(sec, p, 0, table.html)))) {
    return { p, control: null }
  }
  // the paste gives the paragraph its own shape: the table's alignment goes on after it
  ops.applyPara(p, JSON.stringify(table.format))
  const cellCount = call<{ cellCount: number }>('table', () =>
    doc.getTableDimensions(sec, p, control),
  ).cellCount
  const byGrid = new Map(table.cells.map((cell) => [`${cell.row},${cell.col}`, cell]))
  for (let cellIndex = 0; cellIndex < cellCount; cellIndex++) {
    const info = call<{ row: number; col: number }>('cell', () =>
      doc.getCellInfo(sec, p, control, cellIndex),
    )
    const cell = byGrid.get(`${info.row},${info.col}`)
    if (!cell) continue
    const place: Place = {
      kind: 'cell',
      sec: sec,
      para: p,
      step: { controlIndex: control, cellIndex, cellParaIndex: 0 },
    }
    writeStory(cx, opsOf(doc, place), cell.body, body)
    call('cell properties', () =>
      doc.setCellProperties(sec, p, control, cellIndex, JSON.stringify(cell.properties)),
    )
  }
  if (table.repeatHeader) {
    call('table properties', () =>
      doc.setTableProperties(sec, p, control, JSON.stringify({ repeatHeader: true })),
    )
  }
  return { p, control }
}

/**
 * A table inside a cell is built in the body after everything written so
 * far, copied, removed from the body and pasted into the cell paragraph. The
 * engine sets spans, borders, fills and cell margins only on a top-level
 * table (it has no by-path call for them), so every table is built at the
 * top level; one nested deeper is moved into its host before the host moves.
 * When the engine refuses, the table's paragraphs stand in the cell instead.
 */
function writeCellTable(
  cx: WriteContext,
  cursor: ParagraphCursor,
  table: Table,
  body: ParagraphCursor,
): void {
  const doc = cx.doc
  const sec = body.ops.place.sec
  const where = `${placeKey(cursor.ops.place)}/p${cursor.ops.count() - 1}`
  const { p, control } = buildTable(cx, body, table)
  let copied = false
  if (control !== null) {
    copied = !refused(() => call('copy table', () => doc.copyControl(sec, p, '', control)))
    call('table', () => doc.deleteTableControl(sec, p, control))
  }
  body.drop(p)
  const paste = cursor.ops.pasteControl
  if (copied && paste) {
    const q = cursor.start(tableShaping(cx, table))
    if (!refused(() => paste(q))) return
    cursor.drop(q)
  }
  cx.ledger.note('nested_table', where)
  for (const para of flattened(table)) writeBlock(cx, cursor, para, body)
}

const flattened = (table: Table): Para[] =>
  table.cells.flatMap((cell) =>
    cell.body.flatMap((block) => (block.kind === 'para' ? [block] : flattened(block))),
  )

/** runs one object's engine call: true when the engine refused it */
function refused(run: () => unknown): boolean {
  try {
    run()
    return false
  } catch (err) {
    if (!(err instanceof EngineCallError)) throw err
    return true
  }
}

function paraJson(cx: WriteContext, para: Para): string {
  const list = para.shape.list ? cx.listIds(para.shape.list) : null
  return JSON.stringify({
    ...para.format,
    headType: list?.headType ?? 'None',
    numberingId: list?.id ?? 0,
  })
}

function charJson(cx: WriteContext, { faces, ...properties }: CharShape): string {
  return JSON.stringify({
    ...properties,
    fontIds: faces.map((face, slot) => cx.fontId(slot, face)),
  })
}

/** the engine counts characters; a string counts UTF-16 units */
const codePoints = (text: string): number => {
  let n = 0
  for (const _ of text) n++
  return n
}

function placeKey(place: Place): string {
  switch (place.kind) {
    case 'body':
      return 'body'
    case 'cell':
      return `cell${place.para}.${place.step.cellIndex}`
    case 'hf':
      return place.header ? 'header' : 'footer'
  }
}
