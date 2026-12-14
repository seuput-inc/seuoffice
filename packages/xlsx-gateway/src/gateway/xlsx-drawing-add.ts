export class VisualAddError extends Error {}

export interface DrawingAnchor {
  readonly fromRow: number
  readonly fromColumn: number
  readonly fromRowOffset: number
  readonly fromColumnOffset: number
  readonly toRow: number
  readonly toColumn: number
  readonly toRowOffset: number
  readonly toColumnOffset: number
}

export interface ChartAddSeries {
  readonly name: string
  readonly categories: readonly string[]
  readonly values: readonly number[]
  readonly valuesRef?: string | undefined
  readonly categoriesRef?: string | undefined
  readonly color?: string | undefined
  /// Per-point fills (`c:dPt`), keyed by 0-based point index.
  readonly pointColors?: Readonly<Record<string, string>> | undefined
  /// Pie/doughnut whole-ring explosion, % of radius.
  readonly explosionPct?: number | undefined
  /// Per-slice explosion overrides, keyed by 0-based point index.
  readonly pointExplosions?: Readonly<Record<string, number>> | undefined
  /// Combo chart: plot group the series joins ('lineChart' = line, absent or
  /// anything else = column). Untagged series keep Insert Chart's combo
  /// shape — the last series a line on the secondary right axis.
  readonly plot?: 'barChart' | 'lineChart' | undefined
  /// Combo chart: the series rides the secondary axis pair.
  readonly secondaryAxis?: boolean | undefined
}

export interface ChartAdd {
  /// 'combo' plots the last series as a line on a secondary right axis, the
  /// rest as clustered columns (single series degrades to plain columns).
  readonly chartType:
    'column' | 'bar' | 'line' | 'area' | 'pie' | 'scatter' | 'radar' | 'doughnut' | 'combo'
  readonly title: string
  readonly series: readonly ChartAddSeries[]
  readonly legend?: 'none' | 'right' | 'bottom' | 'top' | 'left' | undefined
  readonly dataLabels?: 'none' | 'value' | 'percent' | 'category-percent' | undefined
  readonly dataLabelPosition?: 'center' | 'inside-end' | 'outside-end' | undefined
  /// c:numFmt formatCode, written with sourceLinked="0".
  readonly dataLabelFormat?: string | undefined
  readonly axisTitles?:
    | {
        readonly category?: string | undefined
        readonly value?: string | undefined
      }
    | undefined
  /// Bar/line/area stacking; unset writes clustered/standard.
  readonly grouping?: 'clustered' | 'stacked' | 'percentStacked' | 'standard' | undefined
  /// true adds value-axis major gridlines; false/unset writes none.
  readonly gridlines?: boolean | undefined
  readonly valueAxis?:
    | {
        readonly min?: number | undefined
        readonly max?: number | undefined
      }
    | undefined
  readonly gapWidthPct?: number | undefined
  readonly holeSizePct?: number | undefined
  readonly altText?: string | undefined
  readonly editAs?: 'twoCell' | 'oneCell' | 'absolute' | undefined
  /// Part path of the PivotTable this chart is bound to
  /// (`xl/pivotTables/pivotTableN.xml`). The save resolves it against the
  /// package; an unresolvable path degrades to a
  /// regular chart rather than failing the save.
  readonly pivotTablePath?: string | undefined
  /// Resolved `<c:pivotSource>/<c:name>` value (`[]Sheet!PivotTable`), set by
  /// the save; the chart writer emits the pivotSource block (and
  /// the matching c:pivotFmts) only when it is present.
  readonly pivotSourceName?: string | undefined
}

/// Anchor-level properties a session visual carries into the file:
/// rotation/flip on a:xfrm, descr/hlinkClick on cNvPr, editAs on the anchor.
export interface VisualAddProperties {
  readonly rotation?: number | undefined
  readonly flipH?: boolean | undefined
  readonly flipV?: boolean | undefined
  /// a:xfrm ext in EMU; written when the shape is rotated so the reload can
  /// restore the true frame from the rotated anchor bounds.
  readonly frameSize?: { readonly width: number; readonly height: number } | undefined
  readonly altText?: string | undefined
  readonly hyperlink?: string | undefined
  readonly editAs?: 'twoCell' | 'oneCell' | 'absolute' | undefined
}

export interface ShapeAdd extends VisualAddProperties {
  readonly shapeType: string
  readonly fillColor?: string | undefined
  /// `#rrggbb` outline, "none" for an explicit no-line; absent keeps the
  /// default (gray hairline on text boxes, no outline on other shapes).
  readonly lineColor?: string | undefined
  readonly text?: string | undefined
  readonly isTextBox?: boolean | undefined
}

export interface ImageAdd extends VisualAddProperties {
  readonly mediaType: 'image/png' | 'image/jpeg' | 'image/gif'
  readonly base64: string
  /// a:alphaModFix amt as 0..1; absent or 1 writes none.
  readonly opacity?: number | undefined
  /// a:srcRect as 0..1 fractions cut from each source edge.
  readonly crop?:
    | {
        readonly left: number
        readonly top: number
        readonly right: number
        readonly bottom: number
      }
    | undefined
}

export function relsPathFor(partPath: string): string {
  const slash = partPath.lastIndexOf('/')
  return `${partPath.slice(0, slash)}/_rels/${partPath.slice(slash + 1)}.rels`
}

export function resolveRelTarget(fromPart: string, target: string): string {
  const trimmed = target.trim()
  const withoutFragment = trimmed.split('#', 1)[0] ?? ''
  if (withoutFragment.length === 0) throw new Error('Invalid OPC relationship target.')
  let decoded: string
  try {
    decoded = decodeURIComponent(withoutFragment)
  } catch {
    throw new Error('Invalid OPC relationship target.')
  }
  if (
    decoded.length === 0 ||
    decoded.includes('\0') ||
    decoded.startsWith('//') ||
    decoded.startsWith('\\') ||
    /^[A-Za-z][A-Za-z0-9+.-]*:/.test(decoded)
  ) {
    throw new Error('Invalid OPC relationship target.')
  }
  const base = decoded.startsWith('/')
    ? []
    : fromPart
        .replaceAll('\\', '/')
        .split('/')
        .slice(0, -1)
        .filter((segment) => segment !== '' && segment !== '.')
  for (const segment of decoded.replaceAll('\\', '/').split('/')) {
    if (segment === '' || segment === '.') continue
    if (segment === '..') {
      if (base.pop() === undefined) throw new Error('Invalid OPC relationship target.')
      continue
    }
    base.push(segment)
  }
  const resolved = base.join('/')
  if (resolved.length === 0) throw new Error('Invalid OPC relationship target.')
  return resolved
}
