//! Live Profiler and DeepTrace state for the editor.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;

use glam::Vec2;
use prism_app::render_graph_report::RenderGraphReport;
use prism_app::RenderStats;
use prism_engine::util::timing::{live_spans_to_chrome_json, TraceSpan};
use prism_ui::elements::text;
use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::widgets::{info_row, search_bar, themed_panel_shell};

const MAX_HISTORY_FRAMES: usize = 120;
const MAX_DEEPTRACE_SPANS: usize = 4096;
const MAX_HITCH_RECORDS: usize = 10;
const EDITOR_HITCH_THRESHOLD_MS: f32 = 16.67;

/// Active sub-view inside the Profiler window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfilerTab {
    #[default]
    Overview,
    EditorProfiler,
    Graphic,
    Memory,
    DeepTrace,
}

/// Per-frame self-profiling breakdown for the self-hosted editor.
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorFrameTimings {
    pub tick_ms: f32,
    pub ui_build_ms: f32,
    pub ui_layout_ms: f32,
    pub ui_input_ms: f32,
    pub ui_draw_list_ms: f32,
    pub bridge_submit_ms: f32,
    pub ui_nodes: usize,
    pub draw_commands: usize,
    pub open_windows: usize,
    pub idle_skipped: bool,
    pub active_animations: bool,
}

impl EditorFrameTimings {
    /// Name and duration of the slowest editor phase in this frame.
    pub fn dominant_phase(&self) -> (&'static str, f32) {
        let phases = [
            ("ui_build", self.ui_build_ms),
            ("ui_layout", self.ui_layout_ms),
            ("ui_input", self.ui_input_ms),
            ("ui_draw_list", self.ui_draw_list_ms),
            ("bridge_submit", self.bridge_submit_ms),
        ];
        phases
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or(("idle", 0.0))
    }
}

/// Captured slow editor frame for hitch diagnosis.
#[derive(Clone, Debug)]
pub struct EditorHitchRecord {
    pub frame: u64,
    pub tick_ms: f32,
    pub dominant_phase: &'static str,
    pub dominant_ms: f32,
    pub ui_nodes: usize,
    pub draw_commands: usize,
}

/// Host/editor CPU memory and scene footprint snapshot.
#[derive(Clone, Copy, Debug, Default)]
pub struct MemorySnapshot {
    pub process_rss_bytes: Option<u64>,
    pub entities: usize,
    pub assets: usize,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub ui_nodes: usize,
    pub draw_commands: usize,
    pub deeptrace_spans: usize,
}

/// Live profiler metrics and DeepTrace span buffer.
#[derive(Clone, Debug)]
pub struct ProfilerState {
    pub live: bool,
    pub tab: ProfilerTab,
    pub deeptrace_enabled: bool,
    pub deeptrace_filter: String,
    pub deeptrace_selected_frame: Option<u64>,
    pub deeptrace_spans: Vec<TraceSpan>,
    pub latest_stats: RenderStats,
    pub cpu_history: VecDeque<f32>,
    pub gpu_history: VecDeque<f32>,
    pub latest_editor: EditorFrameTimings,
    pub editor_history: VecDeque<f32>,
    pub editor_frame_seq: u64,
    pub rebuilt_frames: u64,
    pub idle_skipped_frames: u64,
    pub hitch_count: u64,
    pub recent_hitches: VecDeque<EditorHitchRecord>,
    pub memory: MemorySnapshot,
    pub export_status: Option<String>,
}

impl Default for ProfilerState {
    fn default() -> Self {
        Self {
            live: true,
            tab: ProfilerTab::Overview,
            deeptrace_enabled: false,
            deeptrace_filter: String::new(),
            deeptrace_selected_frame: None,
            deeptrace_spans: Vec::new(),
            latest_stats: RenderStats::default(),
            cpu_history: VecDeque::with_capacity(MAX_HISTORY_FRAMES),
            gpu_history: VecDeque::with_capacity(MAX_HISTORY_FRAMES),
            latest_editor: EditorFrameTimings::default(),
            editor_history: VecDeque::with_capacity(MAX_HISTORY_FRAMES),
            editor_frame_seq: 0,
            rebuilt_frames: 0,
            idle_skipped_frames: 0,
            hitch_count: 0,
            recent_hitches: VecDeque::with_capacity(MAX_HITCH_RECORDS),
            memory: MemorySnapshot::default(),
            export_status: None,
        }
    }
}

impl ProfilerState {
    /// Record a new [`RenderStats`] sample when live profiling is active.
    pub fn push_stats(&mut self, stats: &RenderStats) {
        if !self.live {
            return;
        }
        if stats.render_seq == self.latest_stats.render_seq && stats.render_seq != 0 {
            return;
        }
        self.latest_stats = stats.clone();
        push_bounded(
            &mut self.cpu_history,
            stats.frame_time_ms,
            MAX_HISTORY_FRAMES,
        );
        if let Some(gpu) = stats.gpu_timings.as_ref().filter(|g| g.supported) {
            push_bounded(
                &mut self.gpu_history,
                gpu.frame_or_total_ms(),
                MAX_HISTORY_FRAMES,
            );
        }
    }

    /// Record one editor tick's self-profiling timings and track hitches above 16.67 ms.
    pub fn record_editor_frame(&mut self, timings: EditorFrameTimings) {
        if !self.live {
            return;
        }
        self.editor_frame_seq = self.editor_frame_seq.saturating_add(1);
        self.latest_editor = timings;
        if timings.idle_skipped {
            self.idle_skipped_frames = self.idle_skipped_frames.saturating_add(1);
        } else {
            self.rebuilt_frames = self.rebuilt_frames.saturating_add(1);
        }
        push_bounded(
            &mut self.editor_history,
            timings.tick_ms,
            MAX_HISTORY_FRAMES,
        );
        if timings.tick_ms > EDITOR_HITCH_THRESHOLD_MS {
            self.hitch_count = self.hitch_count.saturating_add(1);
            let (dominant_phase, dominant_ms) = timings.dominant_phase();
            if self.recent_hitches.len() >= MAX_HITCH_RECORDS {
                self.recent_hitches.pop_front();
            }
            self.recent_hitches.push_back(EditorHitchRecord {
                frame: self.editor_frame_seq,
                tick_ms: timings.tick_ms,
                dominant_phase,
                dominant_ms,
                ui_nodes: timings.ui_nodes,
                draw_commands: timings.draw_commands,
            });
        }
    }

    /// Update the live host/editor memory snapshot.
    pub fn record_memory(&mut self, mut snapshot: MemorySnapshot) {
        if !self.live {
            return;
        }
        snapshot.process_rss_bytes = read_process_rss_bytes();
        self.memory = snapshot;
    }

    /// Clear recorded editor hitches and counters.
    pub fn clear_editor_hitches(&mut self) {
        self.hitch_count = 0;
        self.recent_hitches.clear();
    }

    /// Append newly drained DeepTrace CPU spans, keeping the buffer bounded.
    pub fn push_trace_spans(&mut self, spans: Vec<TraceSpan>) {
        if spans.is_empty() {
            return;
        }
        self.deeptrace_spans.extend(spans);
        if self.deeptrace_spans.len() > MAX_DEEPTRACE_SPANS {
            let excess = self.deeptrace_spans.len() - MAX_DEEPTRACE_SPANS;
            self.deeptrace_spans.drain(..excess);
        }
    }

    /// Return distinct frame numbers present in the DeepTrace buffer, newest first.
    pub fn available_frames(&self) -> Vec<u64> {
        let mut set = BTreeSet::new();
        for span in &self.deeptrace_spans {
            set.insert(span.frame);
        }
        set.into_iter().rev().collect()
    }

    /// Return spans matching the selected frame and text filter.
    pub fn filtered_spans(&self) -> Vec<&TraceSpan> {
        let query = self.deeptrace_filter.trim().to_ascii_lowercase();
        let target_frame = self
            .deeptrace_selected_frame
            .or_else(|| self.deeptrace_spans.last().map(|s| s.frame));
        self.deeptrace_spans
            .iter()
            .filter(|span| {
                if let Some(frame) = target_frame {
                    if span.frame != frame {
                        return false;
                    }
                }
                if query.is_empty() {
                    return true;
                }
                span.name.to_ascii_lowercase().contains(&query)
                    || span.thread_name.to_ascii_lowercase().contains(&query)
                    || span.detail.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    /// Clear all buffered DeepTrace spans and frame selection.
    pub fn clear_trace(&mut self) {
        self.deeptrace_spans.clear();
        self.deeptrace_selected_frame = None;
        self.export_status = None;
    }

    /// Write buffered DeepTrace spans to a Chrome Trace Event JSON file.
    pub fn export_chrome_trace(&self, path: &Path) -> std::io::Result<usize> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = live_spans_to_chrome_json(&self.deeptrace_spans);
        std::fs::write(path, json)?;
        Ok(self.deeptrace_spans.len())
    }
}

fn push_bounded(buf: &mut VecDeque<f32>, val: f32, cap: usize) {
    if !val.is_finite() || val < 0.0 {
        return;
    }
    if buf.len() >= cap {
        buf.pop_front();
    }
    buf.push_back(val);
}

/// Build the Profiler window body using existing widget templates and theme tokens.
pub fn build_profiler_body(
    theme: &Theme,
    title: &str,
    state: &ProfilerState,
    report: Option<&RenderGraphReport>,
    simulation_paused: bool,
) -> ElementBox {
    let mut root = themed_panel_shell(theme, title)
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(toggle_button(
                    "prof:pause_sim",
                    if simulation_paused {
                        "Resume Project"
                    } else {
                        "Pause Project"
                    },
                    simulation_paused,
                ))
                .child(button("prof:step_sim", "Step"))
                .child(toggle_button("prof:live", "Live", state.live))
                .child(spacer())
                .child(toggle_button(
                    "prof:tab_overview",
                    "Overview",
                    state.tab == ProfilerTab::Overview,
                ))
                .child(toggle_button(
                    "prof:tab_editor",
                    "EditorProfiler",
                    state.tab == ProfilerTab::EditorProfiler,
                ))
                .child(toggle_button(
                    "prof:tab_graphic",
                    "Graphic",
                    state.tab == ProfilerTab::Graphic,
                ))
                .child(toggle_button(
                    "prof:tab_memory",
                    "Memory",
                    state.tab == ProfilerTab::Memory,
                ))
                .child(toggle_button(
                    "prof:tab_deeptrace",
                    "DeepTrace",
                    state.tab == ProfilerTab::DeepTrace,
                )),
        )
        .child(divider(false));

    match state.tab {
        ProfilerTab::Overview => {
            root = root.child(build_overview_tab(theme, state));
        }
        ProfilerTab::EditorProfiler => {
            root = root.child(build_editor_profiler_tab(theme, state));
        }
        ProfilerTab::Graphic => {
            root = root.child(build_graphic_tab(theme, state, report));
        }
        ProfilerTab::Memory => {
            root = root.child(build_memory_tab(theme, state, report));
        }
        ProfilerTab::DeepTrace => {
            root = root.child(build_deeptrace_tab(theme, state));
        }
    }
    root
}

fn build_editor_profiler_tab(theme: &Theme, state: &ProfilerState) -> ElementBox {
    let ed = &state.latest_editor;
    let total_frames = state.rebuilt_frames + state.idle_skipped_frames;
    let skip_pct = if total_frames > 0 {
        (state.idle_skipped_frames as f64 / total_frames as f64) * 100.0
    } else {
        0.0
    };
    let (dom_name, dom_ms) = ed.dominant_phase();

    let mut body = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(6.0)
        .child(info_row(
            theme,
            "Editor Tick",
            &format!(
                "{:.2} ms ({})",
                ed.tick_ms,
                if ed.idle_skipped {
                    "idle-skipped"
                } else {
                    "rebuilt"
                }
            ),
        ))
        .child(info_row(
            theme,
            "UI Build / Layout / Input",
            &format!(
                "{:.2} / {:.2} / {:.2} ms",
                ed.ui_build_ms, ed.ui_layout_ms, ed.ui_input_ms
            ),
        ))
        .child(info_row(
            theme,
            "DrawList / Bridge Submit",
            &format!("{:.2} / {:.2} ms", ed.ui_draw_list_ms, ed.bridge_submit_ms),
        ))
        .child(info_row(
            theme,
            "Slowest Phase",
            &format!("{dom_name} ({dom_ms:.2} ms)"),
        ))
        .child(info_row(
            theme,
            "UI Nodes / Draw Cmds / Windows",
            &format!(
                "{} nodes · {} cmds · {} open",
                ed.ui_nodes, ed.draw_commands, ed.open_windows
            ),
        ))
        .child(info_row(
            theme,
            "Idle Skip Hit Rate",
            &format!(
                "{:.0}% ({} skipped / {} rebuilt)",
                skip_pct, state.idle_skipped_frames, state.rebuilt_frames
            ),
        ));

    if !state.editor_history.is_empty() {
        body = body.child(build_history_strip(theme, &state.editor_history));
    }

    let mut hitch_list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(3.0)
        .scrollable(true, false, Vec2::new(0.0, 180.0));
    if state.recent_hitches.is_empty() {
        hitch_list = hitch_list.child(text(
            theme.muted,
            theme.font_size_small,
            "No editor frame hitches (> 16.67 ms) recorded",
        ));
    } else {
        for hitch in state.recent_hitches.iter().rev() {
            hitch_list = hitch_list.child(info_row(
                theme,
                &format!(
                    "#{} {} ({:.2} ms)",
                    hitch.frame, hitch.dominant_phase, hitch.dominant_ms
                ),
                &format!(
                    "{:.2} ms · {} nodes · {} cmds",
                    hitch.tick_ms, hitch.ui_nodes, hitch.draw_commands
                ),
            ));
        }
    }

    body.child(
        row()
            .width(Length::Percent(100.0))
            .justify(Justify::SpaceBetween)
            .align(Align::Center)
            .child(text(
                theme.muted,
                theme.font_size_small,
                format!("Editor Hitches (>16.67 ms): {}", state.hitch_count),
            ))
            .child(button("prof:ed_clear_hitches", "Clear Hitches")),
    )
    .child(hitch_list)
}

fn build_graphic_tab(
    theme: &Theme,
    state: &ProfilerState,
    report: Option<&RenderGraphReport>,
) -> ElementBox {
    let stats = &state.latest_stats;
    let mut body = col().width(Length::Percent(100.0)).grow(1.0).gap(6.0);

    if let Some(gpu) = stats.gpu_timings.as_ref().filter(|g| g.supported) {
        body = body
            .child(info_row(
                theme,
                "GPU Frame / Passes Sum",
                &format!("{:.2} ms / {:.2} ms", gpu.frame_or_total_ms(), gpu.total_ms),
            ))
            .child(info_row(
                theme,
                "Unmeasured GPU Overhead",
                &format!("{:.2} ms", gpu.unmeasured_ms()),
            ));
    } else {
        body = body.child(info_row(theme, "GPU Timings", "n/a (no timestamp queries)"));
    }

    if let Some(rep) = report {
        let visible_calls = rep.draw_calls.iter().filter(|d| d.visible).count();
        let total_tris: u64 = rep.draw_calls.iter().map(|d| d.triangles).sum();
        let total_verts: u64 = rep.draw_calls.iter().filter_map(|d| d.vertices).sum();
        body = body
            .child(info_row(
                theme,
                "Draw Calls (Visible / Total)",
                &format!("{visible_calls} / {}", rep.draw_calls.len()),
            ))
            .child(info_row(
                theme,
                "Triangles / Vertices",
                &format!("{total_tris} tris · {total_verts} verts"),
            ))
            .child(info_row(
                theme,
                "RenderGraph Passes / Targets",
                &format!(
                    "{} passes · {} targets",
                    rep.passes.len(),
                    rep.resources.len()
                ),
            ));
        if let Some(rstats) = rep.stats {
            let cull_pct = if rstats.occlusion_tested > 0 {
                (rstats.occlusion_culled as f64 / rstats.occlusion_tested as f64) * 100.0
            } else {
                0.0
            };
            body = body.child(info_row(
                theme,
                "Occlusion Culling",
                &format!(
                    "{} / {} culled ({:.1}%)",
                    rstats.occlusion_culled, rstats.occlusion_tested, cull_pct
                ),
            ));
        }
    } else {
        body = body.child(text(
            theme.muted,
            theme.font_size_small,
            "Waiting for RenderGraph snapshot...",
        ));
    }

    let mut pass_list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(3.0)
        .scrollable(true, false, Vec2::new(0.0, 200.0));
    if let Some(gpu) = stats.gpu_timings.as_ref().filter(|g| g.supported) {
        let total = gpu.frame_or_total_ms().max(0.001);
        for pass in &gpu.passes {
            let pct = ((pass.ms / total) * 100.0).clamp(0.0, 100.0);
            pass_list = pass_list.child(info_row(
                theme,
                &pass.name,
                &format!("{:.2} ms ({:.0}%)", pass.ms, pct),
            ));
        }
    }
    body.child(text(
        theme.muted,
        theme.font_size_small,
        "GPU Pass Breakdown",
    ))
    .child(pass_list)
}

fn build_memory_tab(
    theme: &Theme,
    state: &ProfilerState,
    report: Option<&RenderGraphReport>,
) -> ElementBox {
    let mem = &state.memory;
    let rss_str = mem
        .process_rss_bytes
        .map(format_mb)
        .unwrap_or_else(|| "n/a".to_string());

    let mut body = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(6.0)
        .child(info_row(theme, "Process RSS (Host + Engine)", &rss_str))
        .child(info_row(
            theme,
            "Editor Scene (Entities / Assets)",
            &format!("{} entities · {} assets", mem.entities, mem.assets),
        ))
        .child(info_row(
            theme,
            "Editor UI (Nodes / Draw Cmds)",
            &format!("{} nodes · {} cmds", mem.ui_nodes, mem.draw_commands),
        ))
        .child(info_row(
            theme,
            "Undo / DeepTrace Buffers",
            &format!(
                "{} undo / {} redo · {} spans",
                mem.undo_depth, mem.redo_depth, mem.deeptrace_spans
            ),
        ));

    if let Some(rep) = report {
        if let Some(rstats) = rep.stats {
            let util = if rstats.suballoc_reserved_bytes > 0 {
                (rstats.suballoc_active_bytes as f64 / rstats.suballoc_reserved_bytes as f64)
                    * 100.0
            } else {
                0.0
            };
            body = body
                .child(divider(false))
                .child(info_row(
                    theme,
                    "Resident Textures",
                    &format!("{} ({})", rstats.textures, format_mb(rstats.texture_bytes)),
                ))
                .child(info_row(
                    theme,
                    "Resident Meshes",
                    &format!("{} ({})", rstats.meshes, format_mb(rstats.mesh_bytes)),
                ))
                .child(info_row(
                    theme,
                    "Resident Materials",
                    &format!(
                        "{} ({})",
                        rstats.materials,
                        format_mb(rstats.material_bytes)
                    ),
                ))
                .child(info_row(
                    theme,
                    "VRAM Suballocation",
                    &format!(
                        "{} / {} ({:.0}%)",
                        format_mb(rstats.suballoc_active_bytes),
                        format_mb(rstats.suballoc_reserved_bytes),
                        util
                    ),
                ));
        }
        let rg_bytes: u64 = rep.resources.iter().filter_map(|r| r.size_bytes).sum();
        body = body.child(info_row(
            theme,
            "RenderGraph Targets",
            &format!("{} targets ({})", rep.resources.len(), format_mb(rg_bytes)),
        ));
    } else {
        body = body.child(text(
            theme.muted,
            theme.font_size_small,
            "Waiting for GPU / VRAM report...",
        ));
    }
    body
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn read_process_rss_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages.saturating_mul(4096))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn build_overview_tab(theme: &Theme, state: &ProfilerState) -> ElementBox {
    let stats = &state.latest_stats;
    let gpu_ms = stats
        .gpu_timings
        .as_ref()
        .filter(|g| g.supported)
        .map(|g| format!("{:.2} ms", g.frame_or_total_ms()))
        .unwrap_or_else(|| "n/a".to_string());

    let mut body = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(6.0)
        .child(info_row(
            theme,
            "CPU Frame",
            &format!("{:.2} ms ({:.0} FPS)", stats.frame_time_ms, stats.fps),
        ))
        .child(info_row(theme, "GPU Frame", &gpu_ms))
        .child(info_row(
            theme,
            "Render Frame",
            &format!("#{}", stats.render_seq),
        ));

    if let Some(pt) = stats.pt_frame_count {
        body = body.child(info_row(theme, "PT Samples", &pt.to_string()));
    }
    if let Some(cpu) = stats.frame_stats.cpu.as_ref() {
        body = body.child(info_row(
            theme,
            "CPU p50 / p99 / 1% Low",
            &format!(
                "{:.2} / {:.2} ms · {:.0} FPS",
                cpu.p50_ms, cpu.p99_ms, cpu.low_1pct_fps
            ),
        ));
    }

    if !state.cpu_history.is_empty() {
        body = body.child(build_history_strip(theme, &state.cpu_history));
    }

    let mut pass_list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(4.0)
        .scrollable(true, false, Vec2::new(0.0, 240.0));
    if let Some(gpu) = stats.gpu_timings.as_ref().filter(|g| g.supported) {
        let total = gpu.frame_or_total_ms().max(0.001);
        for pass in &gpu.passes {
            let pct = ((pass.ms / total) * 100.0).clamp(0.0, 100.0);
            pass_list = pass_list.child(info_row(
                theme,
                &pass.name,
                &format!("{:.2} ms ({:.0}%)", pass.ms, pct),
            ));
        }
    } else {
        pass_list = pass_list.child(text(
            theme.muted,
            theme.font_size_small,
            "GPU timestamps unavailable",
        ));
    }
    body.child(text(theme.muted, theme.font_size_small, "GPU Passes"))
        .child(pass_list)
}

fn build_history_strip(theme: &Theme, history: &VecDeque<f32>) -> ElementBox {
    let start = history.len().saturating_sub(32);
    let max_ms = history
        .iter()
        .skip(start)
        .copied()
        .fold(16.67_f32, f32::max)
        .max(1.0);
    let mut bars = row()
        .width(Length::Percent(100.0))
        .height(Length::Px(36.0))
        .pad(4.0)
        .gap(2.0)
        .align(Align::End)
        .radius(4.0)
        .bg(theme.bg)
        .border(1.0, theme.border_subtle);
    for &ms in history.iter().skip(start) {
        let h = ((ms / max_ms) * 28.0).clamp(2.0, 28.0);
        bars = bars.child(
            col()
                .grow(1.0)
                .height(Length::Px(h))
                .radius(1.0)
                .bg(theme.accent),
        );
    }
    bars
}

fn build_deeptrace_tab(theme: &Theme, state: &ProfilerState) -> ElementBox {
    let frames = state.available_frames();
    let mut frame_strip = row()
        .width(Length::Percent(100.0))
        .gap(4.0)
        .child(toggle_button(
            "prof:dt_frame_latest",
            "Latest",
            state.deeptrace_selected_frame.is_none(),
        ));
    for frame in frames.iter().take(5) {
        frame_strip = frame_strip.child(toggle_button(
            ("prof:dt_frame", *frame),
            format!("#{frame}"),
            state.deeptrace_selected_frame == Some(*frame),
        ));
    }

    let spans = state.filtered_spans();
    let mut span_list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(3.0)
        .scrollable(true, false, Vec2::new(0.0, 320.0));
    if spans.is_empty() {
        let msg = if state.deeptrace_enabled {
            "Waiting for DeepTrace spans..."
        } else {
            "Enable Record to capture nested CPU DeepTrace spans"
        };
        span_list = span_list.child(text(theme.muted, theme.font_size_small, msg));
    } else {
        for span in spans.iter().rev().take(120) {
            let indent = (span.depth as f32 * 12.0).min(72.0);
            let label_str = if span.detail.is_empty() {
                format!("[{}] {}", span.thread_name, span.name)
            } else {
                format!("[{}] {} ({})", span.thread_name, span.name, span.detail)
            };
            span_list = span_list.child(
                row()
                    .width(Length::Percent(100.0))
                    .padding(Edges {
                        left: 8.0 + indent,
                        right: 8.0,
                        top: 3.0,
                        bottom: 3.0,
                    })
                    .radius(4.0)
                    .bg(theme.panel_alt)
                    .justify(Justify::SpaceBetween)
                    .align(Align::Center)
                    .child(text(theme.text_soft, theme.font_size_small, label_str))
                    .child(text(
                        theme.text,
                        theme.font_size_small,
                        format!("{:.3} ms", span.duration_ms),
                    )),
            );
        }
    }

    let mut tab = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(6.0)
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(toggle_button(
                    "prof:dt_toggle",
                    if state.deeptrace_enabled {
                        "Recording"
                    } else {
                        "Record"
                    },
                    state.deeptrace_enabled,
                ))
                .child(button("prof:dt_clear", "Clear"))
                .child(button("prof:dt_export", "Export JSON"))
                .child(text(
                    theme.muted,
                    theme.font_size_small,
                    format!("{} spans", state.deeptrace_spans.len()),
                )),
        )
        .child(search_bar(
            "prof:dt_filter",
            &state.deeptrace_filter,
            "Filter spans or threads...",
        ))
        .child(frame_strip)
        .child(span_list);

    if let Some(status) = state.export_status.as_deref() {
        tab = tab.child(text(theme.text_soft, theme.font_size_small, status));
    }
    tab
}

const STATIC_PROFILER_ACTIONS: &[(&str, EditorCommand)] = &[
    ("prof:pause_sim", EditorCommand::ToggleProjectPause),
    ("prof:step_sim", EditorCommand::StepProjectFrame),
    ("prof:live", EditorCommand::ToggleProfilerLive),
    (
        "prof:tab_overview",
        EditorCommand::SetProfilerTab(ProfilerTab::Overview),
    ),
    (
        "prof:tab_editor",
        EditorCommand::SetProfilerTab(ProfilerTab::EditorProfiler),
    ),
    (
        "prof:tab_graphic",
        EditorCommand::SetProfilerTab(ProfilerTab::Graphic),
    ),
    (
        "prof:tab_memory",
        EditorCommand::SetProfilerTab(ProfilerTab::Memory),
    ),
    (
        "prof:tab_deeptrace",
        EditorCommand::SetProfilerTab(ProfilerTab::DeepTrace),
    ),
    ("prof:ed_clear_hitches", EditorCommand::ClearEditorHitches),
    ("prof:dt_toggle", EditorCommand::ToggleDeepTrace),
    ("prof:dt_clear", EditorCommand::ClearDeepTrace),
    ("prof:dt_export", EditorCommand::ExportDeepTrace),
    (
        "prof:dt_frame_latest",
        EditorCommand::SelectDeepTraceFrame(None),
    ),
];

/// Translate Profiler UI actions into [`EditorCommand`]s.
pub fn handle_profiler_action(
    action: &UiAction,
    state: &ProfilerState,
    cmds: &mut Vec<EditorCommand>,
) -> bool {
    match action {
        UiAction::TextChanged { key, text } => {
            if *key == "prof:dt_filter".into_node_key() {
                cmds.push(EditorCommand::SetDeepTraceFilter(text.clone()));
                return true;
            }
            false
        }
        UiAction::Clicked(key) => {
            for (id, cmd) in STATIC_PROFILER_ACTIONS {
                if *key == (*id).into_node_key() {
                    cmds.push(cmd.clone());
                    return true;
                }
            }
            for frame in state.available_frames().into_iter().take(5) {
                if *key == ("prof:dt_frame", frame).into_node_key() {
                    cmds.push(EditorCommand::SelectDeepTraceFrame(Some(frame)));
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}
