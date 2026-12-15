//! The pivot table engine of the sheets app: bakes the grid and the OOXML
//! definition of a new pivot (`buildPivotLayout`), recomputes the data area of
//! a file's pivot from fresh source values, grows its layout and re-applies
//! its filters and slicers, and shapes pivot chart and timeline data.
//!
//! It is the Rust port of `packages/xlsx-gateway/src/domain/pivot-*.ts` and
//! keeps their results to the bit: JavaScript's number conversions, string
//! trimming and `Date.parse` come from `jscompat`. The JavaScript hosts reach
//! it through one JSON entry, [`call`]: `crates/office-wasm` (`xlsxPivot.call`)
//! for the Electron main, the CLI and Node, and the sheets renderer's
//! synchronous `sheet-ops` reactor.
mod chart;
mod dates;
mod domain;
mod dsl;
mod engine;
mod filters;
mod formula;
mod grouping;
mod grow;
mod imports;
mod js;
mod layout;
mod model;
mod timeline;
mod wire;

pub use wire::call;
