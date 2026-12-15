import { callGateway } from './gateway-wasm'
export class PageSetupError extends Error {}

/// One printed header or footer: Excel's left/center/right sections. Text
/// carries Excel field codes verbatim (&P page, &N pages, &D date, &T time,
/// &F file name, &A sheet name, && literal ampersand).
export interface HeaderFooterParts {
  readonly left?: string | undefined
  readonly center?: string | undefined
  readonly right?: string | undefined
}

export interface SheetPageSetupState {
  readonly sheetName: string
  readonly orientation?: 'portrait' | 'landscape' | undefined
  readonly paperSize?: number | undefined
  readonly scale?: number | undefined
  readonly fitToWidth?: number | undefined
  readonly fitToHeight?: number | undefined
  readonly fitToPage?: boolean | undefined
  readonly margins?: 'normal' | 'wide' | 'narrow' | undefined
  readonly printGridlines?: boolean | undefined
  readonly printHeadings?: boolean | undefined
  readonly showGridlines?: boolean | undefined
  /// Normal-view zoom percent (10-400); 100 drops the attributes.
  readonly zoomScale?: number | undefined
  readonly showFormulas?: boolean | undefined
  readonly showHeadings?: boolean | undefined
  /// Mirrored grid (column A at the right edge of the sheet).
  readonly rightToLeft?: boolean | undefined
  readonly printArea?: string | null | undefined
  readonly printTitles?: string | null | undefined
  readonly frozenRows?: number | undefined
  readonly frozenColumns?: number | undefined
  /// Printed header/footer; null clears that half, undefined keeps it.
  readonly header?: HeaderFooterParts | null | undefined
  readonly footer?: HeaderFooterParts | null | undefined
  /// Manual page breaks (0-based index of the row/column after the break).
  /// Presence replaces the sheet's break set; [] clears all manual breaks.
  readonly rowBreaks?: readonly number[] | undefined
  readonly colBreaks?: readonly number[] | undefined
}

export function applyPageSetupState(worksheetXml: string, state: SheetPageSetupState): string {
  return callGateway('pageSetup', [worksheetXml, state], PageSetupError)
}
