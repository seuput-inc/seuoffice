export class SparklineAddError extends Error {}

export interface SparklineCellAdd {
  readonly cell: string
  /// Sheet-qualified source range, e.g. `Sheet1!A2:F2`.
  readonly sourceRef: string
}

export interface SparklineGroupAdd {
  readonly type: 'line' | 'column' | 'stacked'
  readonly color?: string | undefined
  readonly cells: readonly SparklineCellAdd[]
}

export interface SheetSparklineAddition extends SparklineGroupAdd {
  readonly sheetName: string
}
