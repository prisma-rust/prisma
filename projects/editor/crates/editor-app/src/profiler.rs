//! Live Profiler and DeepTrace state for the editor.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;

use glam::Vec2;
use prism_app::RenderStats;
use prism_engine::util::timing::{live_spans_to_chrome_json, TraceSpan};
use prism_ui::elements::text;
use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::widgets::search_bar;

const MAX_HISTORY_FRAMES: usize = 120;
const MAX_DEEPTRACE_SPANS: usize = 4096;

/// Active sub-view inside the Profiler window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfilerTab {
    #[default]
    Overview,
    DeepTrace,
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

fn info_row(theme: &Theme, label_text: &str, value_text: &str) -> ElementBox {
    row()
        .width(Length::Percent(100.0))
        .padding(Edges::symmetric(8.0, 4.0))
        .radius(4.0)
        .bg(theme.panel_alt)
        .justify(Justify::SpaceBetween)
        .align(Align::Center)
        .child(text(theme.text_soft, theme.font_size_small, label_text))
        .child(text(theme.text, theme.font_size_small, value_text))
}

/// Build the Profiler window body using existing widget templates and theme tokens.
pub fn build_profiler_body(
    theme: &Theme,
    title: &str,
    state: &ProfilerState,
    simulation_paused: bool,
) -> ElementBox {
    let mut root = col()
        .size(Length::Percent(100.0), Length::Percent(100.0))
        .pad(10.0)
        .gap(8.0)
        .bg(theme.panel)
        .child(text(theme.muted, theme.font_size_small, title))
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
        ProfilerTab::DeepTrace => {
            root = root.child(build_deeptrace_tab(theme, state));
        }
    }
    root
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
            if *key == "prof:pause_sim".into_node_key() {
                cmds.push(EditorCommand::ToggleProjectPause);
                return true;
            }
            if *key == "prof:step_sim".into_node_key() {
                cmds.push(EditorCommand::StepProjectFrame);
                return true;
            }
            if *key == "prof:live".into_node_key() {
                cmds.push(EditorCommand::ToggleProfilerLive);
                return true;
            }
            if *key == "prof:tab_overview".into_node_key() {
                cmds.push(EditorCommand::SetProfilerTab(ProfilerTab::Overview));
                return true;
            }
            if *key == "prof:tab_deeptrace".into_node_key() {
                cmds.push(EditorCommand::SetProfilerTab(ProfilerTab::DeepTrace));
                return true;
            }
            if *key == "prof:dt_toggle".into_node_key() {
                cmds.push(EditorCommand::ToggleDeepTrace);
                return true;
            }
            if *key == "prof:dt_clear".into_node_key() {
                cmds.push(EditorCommand::ClearDeepTrace);
                return true;
            }
            if *key == "prof:dt_export".into_node_key() {
                cmds.push(EditorCommand::ExportDeepTrace);
                return true;
            }
            if *key == "prof:dt_frame_latest".into_node_key() {
                cmds.push(EditorCommand::SelectDeepTraceFrame(None));
                return true;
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
