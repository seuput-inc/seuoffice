export declare const WEBKIT_MODELESS_IME_MODULE: string
export declare function isModelessHangulStart(text: string, inputType?: string): boolean
export declare function commitWebKitModelessIme(
  ih: unknown,
  createCommand?: (
    mode: 'body' | 'headerFooter' | 'footnote',
    anchor: unknown,
    text: string,
    ih: unknown,
  ) => unknown,
): void
export declare function adoptWebKitModelessComposition(ih: unknown): boolean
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
  ) => unknown,
): boolean
