//! The slides render layer, ported from `packages/pptx-render/src`: a slide
//! model in, a data-only render tree out (boxes in CSS px, resolved fills and
//! strokes, laid-out text, preset and 3D geometry, chart primitives). Canvas
//! adapters draw the tree; nothing here draws.
//!
//! The host supplies font metrics, dictionary segmentation and media.

pub(crate) mod angles;
pub mod auto_num;
pub mod cell_bevel;
pub mod coords;
pub mod fill;
pub mod image_dpi;
pub mod metrics;
pub mod pattern_fills;
pub mod render_tree;
pub mod wire;

pub mod build_chart;
pub mod build_slide;
pub mod preset_geometry;
pub mod scene3d;
pub mod text_layout;
