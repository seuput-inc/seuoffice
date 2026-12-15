/** something that measures a string in em units (1 = the font size) */
export interface Measurer {
  measure(text: string): number
  /** ascender / descender as a share of the em */
  ascent: number
  descent: number
}

export interface LaidLine {
  /** index into the boxes */
  box: number
  text: string
  /** baseline start, display space */
  x: number
  y: number
}

export interface Layout {
  size: number
  lines: LaidLine[]
  overflowed: boolean
  /** box index the overflow runs past (the last box) */
  overflowBox: number
}
