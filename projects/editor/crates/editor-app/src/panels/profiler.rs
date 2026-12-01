//! Live Profiler and DeepTrace state for the editor.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;

use glam::Vec2;
use prism_app::render_graph_report::RenderGraphReport;
use prism_app::{PassTiming, RenderStats};
use prism_engine::util::timing::{live_spans_to_chrome_json, TraceSpan};
use prism_ui::elements::text;
use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::widgets::{info_row, search_bar, themed_panel_shell};

const MAX_HISTORY_FRAMES: usize = 90;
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

/// Complete per-frame snapshot stored in the Profiler timeline for click-to-inspect.
#[derive(Clone, Debug, Default)]
pub struct ProfilerFrameSample {
    pub render_seq: u64,
    pub fps: f32,
    pub cpu_ms: f32,
    pub gpu_ms: Option<f32>,
    pub gpu_unmeasured_ms: f32,
    pub gpu_passes: Vec<PassTiming>,
    pub editor: EditorFrameTimings,
    pub pt_frame_count: Option<u32>,
    pub process_rss_bytes: Option<u64>,
    pub entities: usize,
    pub assets: usize,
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
    pub history: VecDeque<ProfilerFrameSample>,
    pub selected_frame: Option<usize>,
    pub latest_editor: EditorFrameTimings,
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
            history: VecDeque::with_capacity(MAX_HISTORY_FRAMES),
            selected_frame: None,
            latest_editor: EditorFrameTimings::default(),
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
        let gpu = stats.gpu_timings.as_ref().filter(|g| g.supported);
        let sample = ProfilerFrameSample {
            render_seq: stats.render_seq,
            fps: stats.fps,
            cpu_ms: if stats.frame_time_ms.is_finite() {
                stats.frame_time_ms.max(0.0)
            } else {
                0.0
            },
            gpu_ms: gpu.map(|g| g.frame_or_total_ms().max(0.0)),
            gpu_unmeasured_ms: gpu.map_or(0.0, |g| g.unmeasured_ms()),
            gpu_passes: gpu.map_or_else(Vec::new, |g| g.passes.clone()),
            editor: self.latest_editor,
            pt_frame_count: stats.pt_frame_count,
            process_rss_bytes: self.memory.process_rss_bytes,
            entities: self.memory.entities,
            assets: self.memory.assets,
        };
        if self.history.len() >= MAX_HISTORY_FRAMES {
            self.history.pop_front();
            if let Some(sel) = self.selected_frame {
                self.selected_frame = sel.checked_sub(1);
            }
        }
        self.history.push_back(sample);
    }

    /// Select a specific frame in the timeline and pause live scrolling so it stays inspectable.
    pub fn select_history_frame(&mut self, idx: Option<usize>) {
        match idx {
            Some(i) if i < self.history.len() => {
                self.selected_frame = Some(i);
                self.live = false;
            }
            _ => {
                self.selected_frame = None;
                self.live = true;
            }
        }
    }

    /// Step the selected timeline frame backward or forward by `delta`.
    pub fn step_history_frame(&mut self, delta: isize) {
        if self.history.is_empty() {
            return;
        }
        let base = self.selected_frame.unwrap_or(self.history.len() - 1) as isize;
        let next = (base + delta).clamp(0, (self.history.len() - 1) as isize) as usize;
        self.selected_frame = Some(next);
        self.live = false;
    }

    /// Return the currently inspected frame sample (selected or latest).
    pub fn inspected_sample(&self) -> Option<&ProfilerFrameSample> {
        self.selected_frame
            .and_then(|idx| self.history.get(idx))
            .or_else(|| self.history.back())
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

    if !state.history.is_empty() {
        body = body.child(build_profiler_chart(theme, state, true));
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
    let mut body = col().width(Length::Percent(100.0)).grow(1.0).gap(6.0);

    if let Some(cpu) = state.latest_stats.frame_stats.cpu.as_ref() {
        body = body.child(info_row(
            theme,
            "CPU p50 / p99 / 1% Low",
            &format!(
                "{:.2} / {:.2} ms · {:.0} FPS",
                cpu.p50_ms, cpu.p99_ms, cpu.low_1pct_fps
            ),
        ));
    }

    body = body.child(build_profiler_chart(theme, state, false));
    body.child(build_selected_frame_detail(theme, state))
}

fn chart_legend_chip(theme: &Theme, color: Color, name: &str) -> ElementBox {
    row()
        .gap(4.0)
        .align(Align::Center)
        .child(
            ElementBox::default()
                .size(Length::Px(8.0), Length::Px(8.0))
                .radius(2.0)
                .bg(color),
        )
        .child(text(theme.text_soft, theme.font_size_small, name))
}

fn build_profiler_chart(theme: &Theme, state: &ProfilerState, editor_only: bool) -> ElementBox {
    let count = state.history.len();
    let max_ms = state
        .history
        .iter()
        .map(|s| {
            if editor_only {
                s.editor.tick_ms
            } else {
                s.cpu_ms.max(s.gpu_ms.unwrap_or(0.0))
            }
        })
        .fold(33.33_f32, f32::max)
        .max(1.0);

    let plot_h = 112.0_f32;
    let budget_60_y = plot_h - ((16.67 / max_ms) * plot_h).clamp(2.0, plot_h - 2.0);
    let budget_30_y = plot_h - ((33.33 / max_ms) * plot_h).clamp(2.0, plot_h - 2.0);

    let (primary_col, secondary_col, primary_name, secondary_name) = if editor_only {
        (
            Color::rgb(0.22, 0.75, 0.97),
            Color::rgb(0.65, 0.55, 0.98),
            "Editor Tick",
            "UI Build",
        )
    } else {
        (
            Color::rgb(0.28, 0.85, 0.48),
            Color::rgb(0.96, 0.62, 0.08),
            "CPU",
            "GPU",
        )
    };
    let budget_60_col = Color::rgba(0.28, 0.85, 0.48, 0.42);
    let budget_30_col = Color::rgba(0.95, 0.36, 0.36, 0.48);

    let mut cols_row = row()
        .width(Length::Percent(100.0))
        .height(Length::Px(plot_h))
        .gap(0.0)
        .align(Align::End);
    let mut primary_pts = Vec::with_capacity(count);
    let mut secondary_pts = Vec::with_capacity(count);

    if count == 0 {
        cols_row = cols_row
            .justify(Justify::Center)
            .align(Align::Center)
            .child(text(
                theme.muted,
                theme.font_size_small,
                "Waiting for frame samples...",
            ));
    } else {
        for (idx, sample) in state.history.iter().enumerate() {
            let selected = state.selected_frame == Some(idx);
            let primary_ms = if editor_only {
                sample.editor.tick_ms
            } else {
                sample.cpu_ms
            };
            let secondary_ms = if editor_only {
                sample.editor.ui_build_ms
            } else {
                sample.gpu_ms.unwrap_or(0.0)
            };
            let norm_x = (idx as f32 + 0.5) / (count as f32);
            let primary_norm_y = (1.0 - (primary_ms / max_ms).clamp(0.0, 1.0)).clamp(0.03, 0.97);
            let secondary_norm_y =
                (1.0 - (secondary_ms / max_ms).clamp(0.0, 1.0)).clamp(0.03, 0.97);
            primary_pts.push(Vec2::new(norm_x, primary_norm_y));
            secondary_pts.push(Vec2::new(norm_x, secondary_norm_y));

            let primary_h = ((primary_ms / max_ms) * (plot_h - 4.0)).clamp(2.0, plot_h - 2.0);
            let secondary_h =
                ((secondary_ms / max_ms) * (plot_h - 4.0)).clamp(0.0, primary_h.max(2.0));
            let area_h = (primary_h - secondary_h).max(0.0);
            let is_hitch = primary_ms > EDITOR_HITCH_THRESHOLD_MS;

            let primary_fill = if is_hitch {
                Color::rgba(0.95, 0.36, 0.36, if selected { 0.40 } else { 0.24 })
            } else {
                primary_col.with_alpha(if selected { 0.32 } else { 0.16 })
            };
            let secondary_fill = secondary_col.with_alpha(if selected { 0.42 } else { 0.22 });

            let mut slot = col()
                .key(("prof:frame_slot", idx as u64))
                .grow(1.0)
                .height(Length::Percent(100.0))
                .justify(Justify::End)
                .clickable()
                .hover_bg(theme.row_hover)
                .tooltip(format!(
                    "#{} · CPU {:.2}ms · GPU {} · UI {:.2}ms",
                    sample.render_seq,
                    sample.cpu_ms,
                    sample
                        .gpu_ms
                        .map(|g| format!("{g:.2}ms"))
                        .unwrap_or_else(|| "n/a".to_string()),
                    sample.editor.tick_ms
                ));
            if selected {
                slot = slot
                    .bg(theme.selection.with_alpha(0.28))
                    .border(1.0, theme.text_strong.with_alpha(0.85));
            }
            slot = slot.child(spacer());
            if area_h > 0.5 {
                slot = slot.child(
                    col()
                        .width(Length::Percent(100.0))
                        .height(Length::Px(area_h))
                        .bg(primary_fill),
                );
            }
            if secondary_h > 0.5 {
                slot = slot.child(
                    col()
                        .width(Length::Percent(100.0))
                        .height(Length::Px(secondary_h))
                        .bg(secondary_fill),
                );
            }
            cols_row = cols_row.child(slot);
        }
    }

    let mut plot_box = col()
        .width(Length::Percent(100.0))
        .height(Length::Px(plot_h))
        .radius(4.0)
        .bg(theme.panel_alt)
        .border(1.0, theme.border_subtle)
        .clip()
        .child(
            ElementBox::default()
                .absolute(0.0, budget_60_y)
                .size(Length::Percent(100.0), Length::Px(1.0))
                .bg(budget_60_col),
        )
        .child(
            ElementBox::default()
                .absolute(0.0, budget_30_y)
                .size(Length::Percent(100.0), Length::Px(1.0))
                .bg(budget_30_col),
        )
        .child(
            text(budget_60_col, 10.0, "60fps 16.7ms").absolute(6.0, (budget_60_y - 13.0).max(2.0)),
        )
        .child(
            text(budget_30_col, 10.0, "30fps 33.3ms").absolute(6.0, (budget_30_y - 13.0).max(2.0)),
        )
        .child(cols_row);

    if count >= 2 {
        plot_box = plot_box
            .child(
                polyline(secondary_pts, secondary_col, 1.5)
                    .absolute(0.0, 0.0)
                    .size(Length::Percent(100.0), Length::Percent(100.0)),
            )
            .child(
                polyline(primary_pts, primary_col, 2.0)
                    .absolute(0.0, 0.0)
                    .size(Length::Percent(100.0), Length::Percent(100.0)),
            );
    }

    let mut header = row()
        .width(Length::Percent(100.0))
        .gap(8.0)
        .align(Align::Center)
        .child(chart_legend_chip(theme, primary_col, primary_name))
        .child(chart_legend_chip(theme, secondary_col, secondary_name))
        .child(text(
            theme.muted,
            theme.font_size_small,
            format!("max {max_ms:.1}ms"),
        ))
        .child(spacer())
        .child(button("prof:frame_prev", "< Prev").height(Length::Px(22.0)))
        .child(button("prof:frame_next", "Next >").height(Length::Px(22.0)));
    if state.selected_frame.is_some() {
        header = header.child(button("prof:frame_live", "Resume Live").height(Length::Px(22.0)));
    }

    col()
        .width(Length::Percent(100.0))
        .pad(8.0)
        .gap(6.0)
        .radius(6.0)
        .bg(theme.bg)
        .border(1.0, theme.border_subtle)
        .child(header)
        .child(plot_box)
}

fn build_selected_frame_detail(theme: &Theme, state: &ProfilerState) -> ElementBox {
    let Some(sample) = state.inspected_sample() else {
        return text(
            theme.muted,
            theme.font_size_small,
            "No frame data captured yet",
        );
    };

    let header_label = if let Some(idx) = state.selected_frame {
        format!(
            "Selected Frame #{} (slot {}/{})",
            sample.render_seq,
            idx + 1,
            state.history.len()
        )
    } else {
        format!("Latest Frame #{}", sample.render_seq)
    };
    let gpu_str = sample
        .gpu_ms
        .map(|g| format!("{g:.2} ms"))
        .unwrap_or_else(|| "n/a".to_string());

    let mut detail = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(4.0)
        .scrollable(true, false, Vec2::new(0.0, 220.0))
        .child(info_row(
            theme,
            &header_label,
            &format!(
                "{:.0} FPS · CPU {:.2} ms · GPU {gpu_str} · UI {:.2} ms",
                sample.fps, sample.cpu_ms, sample.editor.tick_ms
            ),
        ));

    if let Some(pt) = sample.pt_frame_count {
        detail = detail.child(info_row(theme, "PT Samples", &pt.to_string()));
    }

    let ed_total = sample.editor.tick_ms.max(0.001);
    detail = detail
        .child(text(
            theme.muted,
            theme.font_size_small,
            format!(
                "Editor UI Phases ({} nodes · {} cmds · {})",
                sample.editor.ui_nodes,
                sample.editor.draw_commands,
                if sample.editor.idle_skipped {
                    "idle-skipped"
                } else {
                    "rebuilt"
                }
            ),
        ))
        .child(build_metric_bar(
            theme,
            "ui_build",
            sample.editor.ui_build_ms,
            ed_total,
        ))
        .child(build_metric_bar(
            theme,
            "ui_layout",
            sample.editor.ui_layout_ms,
            ed_total,
        ))
        .child(build_metric_bar(
            theme,
            "ui_input",
            sample.editor.ui_input_ms,
            ed_total,
        ))
        .child(build_metric_bar(
            theme,
            "ui_draw_list",
            sample.editor.ui_draw_list_ms,
            ed_total,
        ))
        .child(build_metric_bar(
            theme,
            "bridge_submit",
            sample.editor.bridge_submit_ms,
            ed_total,
        ));

    detail = detail.child(text(theme.muted, theme.font_size_small, "GPU Passes"));
    if sample.gpu_passes.is_empty() {
        detail = detail.child(text(
            theme.muted,
            theme.font_size_small,
            "GPU timestamps unavailable",
        ));
    } else {
        let gpu_total = sample.gpu_ms.unwrap_or(1.0).max(0.001);
        for pass in &sample.gpu_passes {
            detail = detail.child(build_metric_bar(theme, &pass.name, pass.ms, gpu_total));
        }
        if sample.gpu_unmeasured_ms >= 0.05 {
            detail = detail.child(build_metric_bar(
                theme,
                "unmeasured_gap",
                sample.gpu_unmeasured_ms,
                gpu_total,
            ));
        }
    }

    detail
}

fn build_metric_bar(theme: &Theme, label_text: &str, ms: f32, total_ms: f32) -> ElementBox {
    let pct = ((ms / total_ms) * 100.0).clamp(0.0, 100.0);
    let fill_pct = pct.max(if ms > 0.0 { 2.0 } else { 0.0 });
    row()
        .width(Length::Percent(100.0))
        .padding(Edges::symmetric(8.0, 3.0))
        .gap(8.0)
        .radius(4.0)
        .bg(theme.panel_alt)
        .align(Align::Center)
        .child(text(theme.text_soft, theme.font_size_small, label_text).width(Length::Px(130.0)))
        .child(
            row()
                .grow(1.0)
                .height(Length::Px(8.0))
                .radius(4.0)
                .bg(theme.bg)
                .child(
                    col()
                        .width(Length::Percent(fill_pct))
                        .height(Length::Percent(100.0))
                        .radius(4.0)
                        .bg(theme.accent),
                ),
        )
        .child(
            text(
                theme.text,
                theme.font_size_small,
                format!("{ms:.2} ms ({pct:.0}%)"),
            )
            .width(Length::Px(105.0))
            .align_text_right(),
        )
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
        "prof:frame_prev",
        EditorCommand::StepProfilerHistoryFrame(-1),
    ),
    (
        "prof:frame_next",
        EditorCommand::StepProfilerHistoryFrame(1),
    ),
    (
        "prof:frame_live",
        EditorCommand::SelectProfilerHistoryFrame(None),
    ),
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
            for idx in 0..state.history.len() {
                if *key == ("prof:frame_slot", idx as u64).into_node_key() {
                    cmds.push(EditorCommand::SelectProfilerHistoryFrame(Some(idx)));
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}
