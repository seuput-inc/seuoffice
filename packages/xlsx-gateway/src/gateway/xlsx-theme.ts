/// Document theme writer: rewrites xl/theme/theme1.xml's <a:clrScheme> and/or
/// <a:fontScheme> in place. Styles referencing theme slots (color theme=,
/// font scheme=) follow the new theme in Excel; explicit rgb stays verbatim.

export class ThemeStateError extends Error {}

export interface WorkbookThemeState {
  /// #RRGGBB values in theme index order [lt1, dk1, lt2, dk2, accent1-6,
  /// hlink, folHlink].
  readonly colors?: { readonly name: string; readonly values: readonly string[] } | undefined
  readonly fonts?:
    { readonly name: string; readonly major: string; readonly minor: string } | undefined
}
