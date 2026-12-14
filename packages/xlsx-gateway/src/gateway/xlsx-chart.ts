/// Surgical edits to a chart part (xl/charts/chartN.xml): title text, chart
/// type conversion within the axis-based family, and series solid colors.
/// Anything outside the supported envelope throws — fail closed, never
/// corrupt a chart part.

export class ChartEditError extends Error {}
