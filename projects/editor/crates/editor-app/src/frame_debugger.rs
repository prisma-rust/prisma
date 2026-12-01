//! Frame Debugger state and RenderGraph diagnostic controls for the editor.

use std::path::PathBuf;

use glam::Vec2;
use prism_app::render_graph_report::{RenderGraphReport, ReportDrawCall, ReportPass};
use prism_app::{MaterialOverride, RenderDebugControl};
use prism_ui::elements::text;
use prism_ui::prelude::*;

use crate::commands::EditorCommand;

/// Active sub-view inside the Frame Debugger window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameDebuggerTab {
    #[default]
    DrawCalls,
    Passes,
    Resources,
}

/// Interactive Frame Debugger state synchronized with `RenderShared` and `SimulationControl`.
#[derive(Clone, Debug, Default)]
pub struct FrameDebuggerState {
    pub tab: FrameDebuggerTab,
    pub report: Option<RenderGraphReport>,
    pub capture_requested: bool,
    pub selected_pass: Option<usize>,
    pub selected_draw_call: Option<usize>,
    pub draw_range_enabled: bool,
    pub draw_range_end: usize,
    pub debug_control: RenderDebugControl,
    pub dirty_debug_control: bool,
    pub pending_pass_dump: Option<(PathBuf, u64)>,
    pub status_message: Option<String>,
}

impl FrameDebuggerState {
    /// Total number of draw calls in the captured report.
    pub fn draw_call_count(&self) -> usize {
        self.report.as_ref().map_or(0, |r| r.draw_calls.len())
    }

    /// Update the active `RenderDebugControl` draw range from `draw_range_enabled` and `draw_range_end`.
    pub fn sync_draw_range(&mut self) {
        let total = self.draw_call_count();
        if total > 0 && self.draw_range_end > total {
            self.draw_range_end = total;
        }
        self.debug_control.draw_range = if self.draw_range_enabled && total > 0 {
            Some((0, self.draw_range_end.min(total)))
        } else {
            None
        };
        self.dirty_debug_control = true;
    }

    /// Step the draw-call bisection endpoint forward or backward by `delta`.
    pub fn step_draw_call(&mut self, delta: isize) {
        let total = self.draw_call_count();
        if total == 0 {
            return;
        }
        if !self.draw_range_enabled {
            self.draw_range_enabled = true;
            self.draw_range_end = total;
        }
        let next = (self.draw_range_end as isize + delta).clamp(0, total as isize) as usize;
        self.draw_range_end = next;
        self.selected_draw_call = next.checked_sub(1);
        self.sync_draw_range();
    }

    /// Toggle whether `pass_name` is bypassed in the RenderGraph.
    pub fn toggle_bypass_pass(&mut self, pass_name: &str) {
        let key = pass_name.to_ascii_lowercase();
        if let Some(pos) = self
            .debug_control
            .bypassed_passes
            .iter()
            .position(|p| p == &key)
        {
            self.debug_control.bypassed_passes.remove(pos);
        } else {
            self.debug_control.bypassed_passes.push(key);
        }
        self.dirty_debug_control = true;
    }

    /// Return whether `pass_name` is currently bypassed.
    pub fn is_pass_bypassed(&self, pass_name: &str) -> bool {
        self.debug_control.is_pass_bypassed(pass_name)
    }

    /// Update the active material diagnostic override.
    pub fn set_material_override(&mut self, mode: Option<MaterialOverride>) {
        self.debug_control.material_override = mode;
        self.dirty_debug_control = true;
    }

    /// Toggle temporal accumulation freeze.
    pub fn toggle_freeze_temporal(&mut self) {
        self.debug_control.freeze_temporal = !self.debug_control.freeze_temporal;
        self.dirty_debug_control = true;
    }

    /// Toggle pessimistic Vulkan barrier injection.
    pub fn toggle_pessimistic_barrier(&mut self) {
        self.debug_control.pessimistic_barrier = !self.debug_control.pessimistic_barrier;
        self.dirty_debug_control = true;
    }

    /// Reset all Frame Debugger overrides to their defaults.
    pub fn reset_debug_control(&mut self) {
        self.draw_range_enabled = false;
        self.draw_range_end = self.draw_call_count();
        self.debug_control = RenderDebugControl::default();
        self.dirty_debug_control = true;
    }
}

/// Human-readable label for an optional [`MaterialOverride`].
pub fn material_override_label(mode: Option<MaterialOverride>) -> &'static str {
    match mode {
        None => "None",
        Some(MaterialOverride::Normal) => "Normal",
        Some(MaterialOverride::Depth) => "Depth",
        Some(MaterialOverride::Direct) => "Direct",
        Some(MaterialOverride::Shadow) => "Shadow",
        Some(MaterialOverride::Specular) => "Specular",
        Some(MaterialOverride::Metallic) => "Metallic",
        Some(MaterialOverride::Roughness) => "Roughness",
        Some(MaterialOverride::DiffuseIbl) => "Diffuse IBL",
        Some(MaterialOverride::SpecularIbl) => "Specular IBL",
        Some(MaterialOverride::AmbientOcclusion) => "AO",
        Some(MaterialOverride::Emissive) => "Emissive",
        Some(MaterialOverride::Clay) => "Clay",
    }
}

/// Ordered list of diagnostic material override choices exposed in the Frame Debugger UI.
pub const MATERIAL_OVERRIDE_CHOICES: &[Option<MaterialOverride>] = &[
    None,
    Some(MaterialOverride::Normal),
    Some(MaterialOverride::Depth),
    Some(MaterialOverride::Direct),
    Some(MaterialOverride::Shadow),
    Some(MaterialOverride::Clay),
    Some(MaterialOverride::Metallic),
    Some(MaterialOverride::Roughness),
    Some(MaterialOverride::AmbientOcclusion),
];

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

/// Build the Frame Debugger window body using existing widget templates and theme tokens.
pub fn build_frame_debugger_body(
    theme: &Theme,
    title: &str,
    state: &FrameDebuggerState,
    simulation_paused: bool,
) -> ElementBox {
    let mut override_row = row()
        .width(Length::Percent(100.0))
        .gap(4.0)
        .align(Align::Center)
        .child(text(theme.text_soft, theme.font_size_small, "Override:"));
    for (idx, mode) in MATERIAL_OVERRIDE_CHOICES.iter().enumerate() {
        override_row = override_row.child(toggle_button(
            ("fdb:mat_override", idx as u64),
            material_override_label(*mode),
            state.debug_control.material_override == *mode,
        ));
    }

    let draw_count = state.draw_call_count();
    let pass_count = state.report.as_ref().map_or(0, |r| r.passes.len());
    let res_count = state.report.as_ref().map_or(0, |r| r.resources.len());
    let range_label = if state.draw_range_enabled {
        format!("Range 0..{} / {draw_count}", state.draw_range_end)
    } else {
        format!("Range All ({draw_count})")
    };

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
                .child(button("fdb:capture", "Capture & Pause"))
                .child(toggle_button(
                    "fdb:pause_sim",
                    if simulation_paused { "Resume" } else { "Pause" },
                    simulation_paused,
                ))
                .child(button("fdb:step_sim", "Step Frame"))
                .child(button("fdb:pass_dump", "Pass Dump"))
                .child(button("fdb:reset", "Reset")),
        )
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(toggle_button(
                    "fdb:draw_range_toggle",
                    range_label,
                    state.draw_range_enabled,
                ))
                .child(button("fdb:step_prev", "Prev Draw"))
                .child(button("fdb:step_next", "Next Draw"))
                .child(toggle_button(
                    "fdb:freeze_temporal",
                    "Freeze Temporal",
                    state.debug_control.freeze_temporal,
                ))
                .child(toggle_button(
                    "fdb:pessimistic_barrier",
                    "Pessimistic Barrier",
                    state.debug_control.pessimistic_barrier,
                )),
        )
        .child(override_row)
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .child(toggle_button(
                    "fdb:tab_draws",
                    format!("Draw Calls ({draw_count})"),
                    state.tab == FrameDebuggerTab::DrawCalls,
                ))
                .child(toggle_button(
                    "fdb:tab_passes",
                    format!("Passes ({pass_count})"),
                    state.tab == FrameDebuggerTab::Passes,
                ))
                .child(toggle_button(
                    "fdb:tab_resources",
                    format!("Resources ({res_count})"),
                    state.tab == FrameDebuggerTab::Resources,
                )),
        )
        .child(divider(false));

    if let Some(report) = state.report.as_ref() {
        root = root.child(match state.tab {
            FrameDebuggerTab::DrawCalls => build_draw_calls_tab(theme, state, report),
            FrameDebuggerTab::Passes => build_passes_tab(theme, state, report),
            FrameDebuggerTab::Resources => build_resources_tab(theme, report),
        });
    } else {
        root = root.child(
            col()
                .width(Length::Percent(100.0))
                .grow(1.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .child(text(
                    theme.muted,
                    theme.font_size_small,
                    "Click 'Capture & Pause' to snapshot RenderGraph passes and draw calls",
                )),
        );
    }

    if let Some(status) = state.status_message.as_deref() {
        root = root.child(text(theme.text_soft, theme.font_size_small, status));
    }
    root
}

fn build_draw_calls_tab(
    theme: &Theme,
    state: &FrameDebuggerState,
    report: &RenderGraphReport,
) -> ElementBox {
    let mut list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(3.0)
        .scrollable(true, false, Vec2::new(0.0, 260.0));
    if report.draw_calls.is_empty() {
        list = list.child(text(
            theme.muted,
            theme.font_size_small,
            "No draw calls recorded in this frame",
        ));
    } else {
        for (idx, dc) in report.draw_calls.iter().enumerate() {
            let selected = state.selected_draw_call == Some(idx);
            let active_in_range = !state.draw_range_enabled || idx < state.draw_range_end;
            list = list.child(draw_call_row(theme, idx, dc, selected, active_in_range));
        }
    }

    let mut col_box = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(6.0)
        .child(list);

    if let Some(dc) = state
        .selected_draw_call
        .and_then(|idx| report.draw_calls.get(idx))
    {
        let pipeline = dc.pipeline.as_deref().unwrap_or("n/a");
        let pipe_state = dc.state.as_deref().unwrap_or("n/a");
        let verts = dc
            .vertices
            .map(|v| v.to_string())
            .unwrap_or_else(|| "n/a".to_string());
        let sets = if dc.descriptor_sets.is_empty() {
            "none".to_string()
        } else {
            dc.descriptor_sets.join(", ")
        };
        col_box = col_box
            .child(divider(false))
            .child(info_row(theme, "Pipeline", pipeline))
            .child(info_row(theme, "State", pipe_state))
            .child(info_row(
                theme,
                "Geometry",
                &format!(
                    "{} inst · {} tris · {} verts",
                    dc.instances, dc.triangles, verts
                ),
            ))
            .child(info_row(theme, "Descriptor Sets", &sets));
    }
    col_box
}

fn draw_call_row(
    theme: &Theme,
    idx: usize,
    dc: &ReportDrawCall,
    selected: bool,
    active_in_range: bool,
) -> ElementBox {
    let bg = if selected {
        theme.selection
    } else {
        theme.panel_alt
    };
    let fg = if active_in_range {
        theme.text
    } else {
        theme.muted
    };
    row()
        .key(("fdb:draw", idx as u64))
        .width(Length::Percent(100.0))
        .padding(Edges::symmetric(8.0, 4.0))
        .radius(4.0)
        .bg(bg)
        .hover_bg(theme.row_hover)
        .clickable()
        .justify(Justify::SpaceBetween)
        .align(Align::Center)
        .child(text(
            fg,
            theme.font_size_small,
            format!("#{idx} [{}] {}", dc.pass, dc.label),
        ))
        .child(text(
            theme.text_soft,
            theme.font_size_small,
            format!("{} tris", dc.triangles),
        ))
}

fn build_passes_tab(
    theme: &Theme,
    state: &FrameDebuggerState,
    report: &RenderGraphReport,
) -> ElementBox {
    let mut list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(3.0)
        .scrollable(true, false, Vec2::new(0.0, 260.0));
    for (idx, pass) in report.passes.iter().enumerate() {
        list = list.child(pass_row(theme, state, idx, pass));
    }

    let mut col_box = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(6.0)
        .child(list);

    if let Some(pass) = state.selected_pass.and_then(|idx| report.passes.get(idx)) {
        col_box = col_box
            .child(divider(false))
            .child(info_row(theme, "Selected Pass", &pass.name))
            .child(info_row(
                theme,
                "Inputs / Outputs",
                &format!(
                    "{} inputs · {} outputs",
                    pass.inputs.len(),
                    pass.outputs.len()
                ),
            ));
    }
    col_box
}

fn pass_row(
    theme: &Theme,
    state: &FrameDebuggerState,
    idx: usize,
    pass: &ReportPass,
) -> ElementBox {
    let selected = state.selected_pass == Some(idx);
    let bypassed = state.is_pass_bypassed(&pass.name);
    let gpu = pass
        .gpu_ms
        .map(|ms| format!("{ms:.2} ms"))
        .unwrap_or_else(|| "n/a".to_string());
    row()
        .key(("fdb:pass", idx as u64))
        .width(Length::Percent(100.0))
        .padding(Edges::symmetric(8.0, 4.0))
        .radius(4.0)
        .bg(if selected {
            theme.selection
        } else {
            theme.panel_alt
        })
        .hover_bg(theme.row_hover)
        .clickable()
        .justify(Justify::SpaceBetween)
        .align(Align::Center)
        .child(text(
            if bypassed { theme.muted } else { theme.text },
            theme.font_size_small,
            format!("{} ({})", pass.name, pass.kind),
        ))
        .child(
            row()
                .gap(6.0)
                .align(Align::Center)
                .child(text(theme.text_soft, theme.font_size_small, gpu))
                .child(toggle_button(
                    ("fdb:bypass", pass.name.as_str()),
                    if bypassed { "Bypassed" } else { "Bypass" },
                    bypassed,
                )),
        )
}

fn build_resources_tab(theme: &Theme, report: &RenderGraphReport) -> ElementBox {
    let mut list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(4.0)
        .scrollable(true, false, Vec2::new(0.0, 260.0));

    if let Some(stats) = report.stats {
        list = list
            .child(info_row(
                theme,
                "Textures / Meshes / Materials",
                &format!(
                    "{} / {} / {}",
                    stats.textures, stats.meshes, stats.materials
                ),
            ))
            .child(info_row(
                theme,
                "Estimated Resident Bytes",
                &format!("{:.1} MB", stats.total_bytes() as f64 / (1024.0 * 1024.0)),
            ))
            .child(info_row(
                theme,
                "VRAM Suballoc (Active / Reserved)",
                &format!(
                    "{:.1} / {:.1} MB",
                    stats.suballoc_active_bytes as f64 / (1024.0 * 1024.0),
                    stats.suballoc_reserved_bytes as f64 / (1024.0 * 1024.0)
                ),
            ))
            .child(info_row(
                theme,
                "Occlusion (Culled / Tested)",
                &format!("{} / {}", stats.occlusion_culled, stats.occlusion_tested),
            ));
    }

    for res in &report.resources {
        let size_str = match (res.width, res.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ => "dynamic".to_string(),
        };
        let fmt = res.format.as_deref().unwrap_or("unknown");
        list = list.child(info_row(theme, &res.name, &format!("{size_str} · {fmt}")));
    }
    list
}

/// Translate Frame Debugger UI actions into [`EditorCommand`]s.
pub fn handle_frame_debugger_action(
    action: &UiAction,
    state: &FrameDebuggerState,
    cmds: &mut Vec<EditorCommand>,
) -> bool {
    let UiAction::Clicked(key) = action else {
        return false;
    };
    if *key == "fdb:capture".into_node_key() {
        cmds.push(EditorCommand::CaptureFrameDebugger);
        return true;
    }
    if *key == "fdb:pause_sim".into_node_key() {
        cmds.push(EditorCommand::ToggleProjectPause);
        return true;
    }
    if *key == "fdb:step_sim".into_node_key() {
        cmds.push(EditorCommand::StepProjectFrame);
        return true;
    }
    if *key == "fdb:pass_dump".into_node_key() {
        cmds.push(EditorCommand::TriggerPassDump);
        return true;
    }
    if *key == "fdb:reset".into_node_key() {
        cmds.push(EditorCommand::ResetDebuggerOverrides);
        return true;
    }
    if *key == "fdb:draw_range_toggle".into_node_key() {
        cmds.push(EditorCommand::ToggleDebuggerDrawRange);
        return true;
    }
    if *key == "fdb:step_prev".into_node_key() {
        cmds.push(EditorCommand::StepDebuggerDrawCall(-1));
        return true;
    }
    if *key == "fdb:step_next".into_node_key() {
        cmds.push(EditorCommand::StepDebuggerDrawCall(1));
        return true;
    }
    if *key == "fdb:freeze_temporal".into_node_key() {
        cmds.push(EditorCommand::ToggleDebuggerFreezeTemporal);
        return true;
    }
    if *key == "fdb:pessimistic_barrier".into_node_key() {
        cmds.push(EditorCommand::ToggleDebuggerPessimisticBarrier);
        return true;
    }
    if *key == "fdb:tab_draws".into_node_key() {
        cmds.push(EditorCommand::SetFrameDebuggerTab(
            FrameDebuggerTab::DrawCalls,
        ));
        return true;
    }
    if *key == "fdb:tab_passes".into_node_key() {
        cmds.push(EditorCommand::SetFrameDebuggerTab(FrameDebuggerTab::Passes));
        return true;
    }
    if *key == "fdb:tab_resources".into_node_key() {
        cmds.push(EditorCommand::SetFrameDebuggerTab(
            FrameDebuggerTab::Resources,
        ));
        return true;
    }
    for (idx, &mode) in MATERIAL_OVERRIDE_CHOICES.iter().enumerate() {
        if *key == ("fdb:mat_override", idx as u64).into_node_key() {
            cmds.push(EditorCommand::SetDebuggerMaterialOverride(mode));
            return true;
        }
    }
    if let Some(report) = state.report.as_ref() {
        for (idx, pass) in report.passes.iter().enumerate() {
            if *key == ("fdb:bypass", pass.name.as_str()).into_node_key() {
                cmds.push(EditorCommand::ToggleDebuggerPassBypass(pass.name.clone()));
                return true;
            }
            if *key == ("fdb:pass", idx as u64).into_node_key() {
                cmds.push(EditorCommand::SelectDebuggerPass(Some(idx)));
                return true;
            }
        }
        for idx in 0..report.draw_calls.len() {
            if *key == ("fdb:draw", idx as u64).into_node_key() {
                cmds.push(EditorCommand::SelectDebuggerDrawCall(Some(idx)));
                return true;
            }
        }
    }
    false
}
