export class HyperlinkEditError extends Error {}

export interface HyperlinkEdit {
  readonly row: number
  readonly column: number
  /// '#Sheet!A1' = internal anchor (leading '#' stripped into `location`);
  /// anything else = external URL; null removes the link.
  readonly target: string | null
}
