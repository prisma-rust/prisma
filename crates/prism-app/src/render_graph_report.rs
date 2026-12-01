//! Old path of render graph report.
//!
//! DTO and writer sunk into [`prism_render::render_graph_report`] (pure data,
//! editor also uses same one); here only re-export, keep `prism_app::render_graph_report`
//! existing references available.

pub use prism_render::render_graph_report::{
    RenderGraphReport, ReportDrawCall, ReportHandle, ReportPass, ReportResource, ReportSettings,
    ReportStats, ReportWriter, ENV_KEY, MAX_REPORTED_DRAW_CALLS, REFRESH_INTERVAL_FRAMES,
};
