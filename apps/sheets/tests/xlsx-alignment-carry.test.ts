import { describe, expect, it } from 'vitest'

import type { WorkbookStyleEdit } from '@seuoffice/xlsx-gateway/shared/edit-schemas'
import {
  book,
  save,
  worksheet,
  type SaveRequest,
  type SavedBook,
} from '../../../packages/xlsx-gateway/tests/helpers/save-harness'

/** An RTL cell as Excel writes it: right-aligned, explicit reading order, shrink to fit. */
const STYLES = `<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font/></fonts>
  <fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
  <borders count="1"><border/></borders>
  <cellStyleXfs count="1"><xf/></cellStyleXfs>
  <cellXfs count="2"><xf/><xf applyAlignment="1"><alignment horizontal="right" readingOrder="2" shrinkToFit="1" justifyLastLine="1" relativeIndent="2"/></xf></cellXfs>
</styleSheet>`

const CARRIED = ['readingOrder', 'shrinkToFit', 'justifyLastLine', 'relativeIndent']

function xfAt(xml: string, index: number): string {
  const cellXfs = /<cellXfs\b[^>]*>([\s\S]*?)<\/cellXfs>/.exec(xml)?.[1] ?? ''
  const xfs = [...cellXfs.matchAll(/<xf\b[^>]*\/>|<xf\b[^>]*>[\s\S]*?<\/xf>/g)]
  const xf = xfs[index]?.[0]
  // every negative assertion below would pass against '' for the wrong reason
  if (!xf) throw new Error(`no xf at index ${index} in: ${cellXfs}`)
  return xf
}

/// Styles one cell per request in a single save over a book using `styles`:
/// the cell in row N starts in xf `base` and the save applies `style` to it.
/// Returns each cell's xf index after the save and the saved stylesheet.
async function styleCells(
  styles: string,
  requests: readonly { readonly base: number; readonly style: WorkbookStyleEdit }[],
  extra: SaveRequest = {},
): Promise<{ readonly indexes: number[]; readonly styles: string; readonly saved: SavedBook }> {
  const rows = requests
    .map(({ base }, index) => {
      const ref = `A${index + 1}`
      return `<row r="${index + 1}"><c r="${ref}"${base === 0 ? '' : ` s="${base}"`}><v>1</v></c></row>`
    })
    .join('')
  const saved = await save(book({ sheets: worksheet(`<sheetData>${rows}</sheetData>`), styles }), {
    ...extra,
    edits: requests.map(({ style }, row) => ({
      sheetName: 'Sheet1',
      row,
      column: 0,
      writeValue: false,
      cell: { value: null },
      style,
    })),
  })
  const sheet = saved.sheet()
  const indexes = requests.map((_, index) =>
    Number(new RegExp(`<c r="A${index + 1}"(?: s="(\\d+)")?`).exec(sheet)?.[1] ?? 0),
  )
  return { indexes, styles: saved.styles(), saved }
}

/// One style request: the cell's xf index after the save, and the stylesheet.
async function resolveStyle(
  styles: string,
  base: number,
  style: WorkbookStyleEdit,
): Promise<{ readonly index: number; readonly styles: string }> {
  const { indexes, styles: written } = await styleCells(styles, [{ base, style }])
  return { index: indexes[0]!, styles: written }
}

describe('style save alignment carries', () => {
  it('keeps the unmodeled alignment attributes through an unrelated edit', async () => {
    const { index, styles } = await resolveStyle(STYLES, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    for (const name of CARRIED) expect(xf).toContain(name)
    // the edit itself still applies, and the modeled attributes still resolve
    expect(xf).toContain('applyFill="1"')
    expect(xf).toContain('horizontal="right"')
  })

  it('keeps a vertical value the renderer approximates through an unrelated edit', async () => {
    const distributed = STYLES.replace(
      '<alignment horizontal="right"',
      '<alignment horizontal="right" vertical="distributed"',
    )
    const { index, styles } = await resolveStyle(distributed, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    expect(xf).toContain('applyFill="1"')
    expect(xf).toContain('vertical="distributed"')
  })

  it('keeps them when the edit changes alignment itself', async () => {
    const { index, styles } = await resolveStyle(STYLES, 1, { horizontalAlignment: 'center' })
    const xf = xfAt(styles, index)
    expect(xf).toContain('horizontal="center"')
    expect(xf).toContain('readingOrder="2"')
  })

  it('does not read a namespace-prefixed name off the alignment element', async () => {
    // the prefixed spelling is the only place these appear, so anything emitted came from it
    const prefixed = STYLES.replace(
      '<alignment horizontal="right" readingOrder="2" shrinkToFit="1" justifyLastLine="1" relativeIndent="2"/>',
      '<alignment horizontal="right" x14:readingOrder="2" x14:shrinkToFit="1"/>',
    )
    const { index, styles } = await resolveStyle(prefixed, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    // positive witness: this really is the rebuilt xf, not some untouched entry
    expect(xf).toContain('applyFill="1"')
    expect(xf).not.toContain('readingOrder=')
    expect(xf).not.toContain('shrinkToFit=')
  })

  it('does not let a namespaced applyAlignment decide the carry', async () => {
    const prefixed = STYLES.replace(
      '<xf applyAlignment="1"><alignment horizontal="right" readingOrder="2"',
      '<xf x14:applyAlignment="1"><alignment readingOrder="2"',
    )
    const { index, styles } = await resolveStyle(prefixed, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    expect(xf).toContain('applyFill="1"')
    expect(xf).not.toContain('readingOrder=')
  })

  it('carries nothing when the xf holds an element that could own an alignment', async () => {
    // a vendor element can carry both an applyAlignment and an <alignment> of its own, and
    // a regex cannot tell whose it found; main emits no alignment here at all
    const vendor = STYLES.replace(
      '<xf applyAlignment="1"><alignment horizontal="right" readingOrder="2" shrinkToFit="1" justifyLastLine="1" relativeIndent="2"/></xf>',
      '<xf><settings xmlns="urn:vendor" applyAlignment="1"><alignment readingOrder="2"/></settings></xf>',
    )
    const { index, styles } = await resolveStyle(vendor, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    expect(xf).toContain('applyFill="1"')
    expect(xf).not.toContain('<alignment')
    expect(xf).not.toContain('applyAlignment')
  })

  it('carries nothing out of an mc:AlternateContent branch', async () => {
    // main already promotes this branch's horizontal, but horizontal="general" is the
    // default and changes nothing on screen, whereas readingOrder="2" flips the cell
    const alternate = STYLES.replace(
      '<xf applyAlignment="1"><alignment horizontal="right" readingOrder="2" shrinkToFit="1" justifyLastLine="1" relativeIndent="2"/></xf>',
      '<xf><mc:AlternateContent><mc:Choice Requires="x14">' +
        '<alignment horizontal="general" readingOrder="2"/>' +
        '</mc:Choice><mc:Fallback/></mc:AlternateContent></xf>',
    )
    const { index, styles } = await resolveStyle(alternate, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    expect(xf).toContain('applyFill="1"')
    expect(xf).not.toContain('readingOrder=')
  })

  it('does not create an alignment out of carried attributes alone', async () => {
    // no modeled attribute and not applied: emitting one would start applying an
    // alignment the cell was inheriting from its cellStyleXf
    const carriedOnly = STYLES.replace(
      '<xf applyAlignment="1"><alignment horizontal="right" readingOrder="2" shrinkToFit="1" justifyLastLine="1" relativeIndent="2"/></xf>',
      '<xf><alignment readingOrder="2"/></xf>',
    )
    const { index, styles } = await resolveStyle(carriedOnly, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    expect(xf).not.toContain('<alignment')
    expect(xf).not.toContain('applyAlignment')
  })

  it('carries them when a modeled attribute keeps the element alive anyway', async () => {
    // applyAlignment is absent, but horizontal survives, so the element is emitted
    // regardless and the cell already applies whatever it holds
    const notApplied = STYLES.replace('<xf applyAlignment="1">', '<xf>')
    const { index, styles } = await resolveStyle(notApplied, 1, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    expect(xf).toContain('horizontal="right"')
    expect(xf).toContain('readingOrder="2"')
  })

  it('accepts applyAlignment spelled the other xsd:boolean way', async () => {
    const spelled = STYLES.replace('applyAlignment="1"', 'applyAlignment="true"')
      // strip the modeled attribute so only the applyAlignment spelling can decide
      .replace('horizontal="right" readingOrder="2"', 'readingOrder="2"')
    const { index, styles } = await resolveStyle(spelled, 1, { fillColor: '#FF0000' })
    expect(xfAt(styles, index)).toContain('readingOrder="2"')
  })

  it('adds nothing when the base has none of them', async () => {
    const { index, styles } = await resolveStyle(STYLES, 0, { fillColor: '#FF0000' })
    const xf = xfAt(styles, index)
    for (const name of CARRIED) expect(xf).not.toContain(name)
  })
})
