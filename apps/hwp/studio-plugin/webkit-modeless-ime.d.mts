export interface WebKitModelessCommitMeta {
  hfTarget: {
    target: {
      sectionIdx: number
      isHeader: boolean
      applyTo: unknown
      previewPage: unknown
    }
    paraIdx: number
  } | null
  fnTarget: {
    target: {
      sectionIdx: number
      paraIdx: number
      controlIdx: number
      footnoteIndex: number
      pageNum: number
    }
    innerParaIdx: number
  } | null
  bodyLogical: boolean
  fragmentId: number | null
}

export declare const WEBKIT_MODELESS_IME_MODULE: string
export declare function isMacWebKit(nav?: Partial<Navigator>): boolean
export declare function isModelessHangulStart(text: string, inputType?: string): boolean
export declare function commitWebKitModelessIme(
  ih: unknown,
  createCommand?: (
    mode: 'body' | 'headerFooter' | 'footnote',
    anchor: unknown,
    text: string,
    ih: unknown,
    meta?: WebKitModelessCommitMeta,
  ) => unknown,
): void
export declare function adoptWebKitModelessComposition(ih: unknown): boolean
export declare function finishWebKitModelessComposition(
  ih: unknown,
  anchor: unknown,
  finalLength: number,
  fragmentId: number | null,
): boolean
export declare function handleWebKitModelessInput(
  ih: unknown,
  e: InputEvent | undefined,
  text: string,
  charCount: (value: string) => number,
  createCommand?: (
    mode: 'body' | 'headerFooter' | 'footnote',
    anchor: unknown,
    text: string,
    ih: unknown,
    meta?: WebKitModelessCommitMeta,
  ) => unknown,
): boolean
