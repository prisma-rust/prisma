//! Reusable editor UI building blocks that consume [`Theme`] and [`IconSet`] tokens.
//!
//! Panels compose these widgets instead of hand-coding spacing, colors, or borders.

use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::state::GizmoMode;

/// Unified themed panel container with standard padding, gap, header, and divider.
pub fn themed_panel_shell(theme: &Theme, title: impl Into<String>) -> ElementBox {
    col()
        .size(Length::Percent(100.0), Length::Percent(100.0))
        .pad(10.0)
        .gap(8.0)
        .bg(theme.panel)
        .child(prism_ui::elements::text(
            theme.muted,
            theme.font_size_small,
            title,
        ))
        .child(divider(false))
}

/// Standard compact horizontal action/filter bar shared across panels.
pub fn panel_toolbar_row() -> ElementBox {
    row()
        .width(Length::Percent(100.0))
        .height(Length::Px(26.0))
        .gap(6.0)
        .align(Align::Center)
}

/// Standard compact button for panel toolbars and quick actions.
pub fn compact_button(key: impl IntoNodeKey, text_label: impl Into<String>) -> ElementBox {
    button(key, text_label).height(Length::Px(22.0))
}

/// Standard compact toggle button for panel toolbars and viewport HUDs.
pub fn compact_toggle(
    key: impl IntoNodeKey,
    text_label: impl Into<String>,
    active: bool,
) -> ElementBox {
    toggle_button(key, text_label, active).height(Length::Px(22.0))
}

/// Standard key-value row styled with [`Theme`] tokens for tool and diagnostic panels.
pub fn info_row(theme: &Theme, label_text: &str, value_text: &str) -> ElementBox {
    row()
        .width(Length::Percent(100.0))
        .padding(Edges::symmetric(8.0, 4.0))
        .radius(4.0)
        .bg(theme.panel_alt)
        .justify(Justify::SpaceBetween)
        .align(Align::Center)
        .child(prism_ui::elements::text(
            theme.text_soft,
            theme.font_size_small,
            label_text,
        ))
        .child(prism_ui::elements::text(
            theme.text,
            theme.font_size_small,
            value_text,
        ))
}

/// Standard filter/search text input used across Hierarchy, Assets, and Profiler panels.
pub fn search_bar(
    key: impl IntoNodeKey,
    query: impl Into<String>,
    placeholder: impl Into<String>,
) -> ElementBox {
    text_field(key, query, placeholder).height(Length::Px(24.0))
}

/// Standard selectable row for an entity in the scene hierarchy.
pub fn entity_row(id: u32, name: impl Into<String>, selected: bool) -> ElementBox {
    toggle_button(("entity", id), name, selected)
}

/// Collapsible section card with a toggleable header and themed surface border.
pub fn collapsible_section(
    theme: &Theme,
    key: impl IntoNodeKey,
    title: impl Into<String>,
    expanded: bool,
    children: Vec<ElementBox>,
) -> ElementBox {
    let prefix = if expanded { "v " } else { "> " };
    let mut section = col()
        .pad(8.0)
        .gap(6.0)
        .bg(theme.panel_alt)
        .border(1.0, theme.border)
        .radius(4.0)
        .child(toggle_button(
            key,
            format!("{prefix}{}", title.into()),
            expanded,
        ));
    if expanded {
        for child in children {
            section = section.child(child);
        }
    }
    section
}

/// Compact asset reference slot showing the assigned path or `"<None>"`.
pub fn asset_picker(
    key: impl IntoNodeKey,
    field_label: impl Into<String>,
    current_asset: Option<&str>,
    theme: &Theme,
) -> ElementBox {
    let display = current_asset.filter(|s| !s.is_empty()).unwrap_or("<None>");
    row()
        .gap(8.0)
        .align(Align::Center)
        .child(muted_label(field_label).width(Length::Px(120.0)))
        .child(
            button(key, display)
                .grow(1.0)
                .bg(theme.panel_alt)
                .border(1.0, theme.border),
        )
}

/// Modal confirmation card with Confirm and Cancel action buttons.
pub fn confirm_dialog(
    key_prefix: &str,
    title: impl Into<String>,
    message: impl Into<String>,
    confirm_label: impl Into<String>,
    cancel_label: impl Into<String>,
    theme: &Theme,
) -> ElementBox {
    col()
        .pad(14.0)
        .gap(10.0)
        .bg(theme.panel)
        .border(1.0, theme.border)
        .radius(8.0)
        .child(label(title))
        .child(muted_label(message))
        .child(
            row()
                .gap(8.0)
                .justify(Justify::End)
                .child(button((key_prefix, "cancel").into_node_key(), cancel_label))
                .child(
                    button((key_prefix, "confirm").into_node_key(), confirm_label).bg(theme.accent),
                ),
        )
}

/// Icon + label button styled for the editor top toolbar.
pub fn toolbar_button_icon(
    icons: &IconSet,
    theme: &Theme,
    key: impl IntoNodeKey,
    icon: IconKind,
    label_text: &str,
) -> ElementBox {
    row()
        .key(key)
        .padding(Edges::symmetric(9.0, 5.0))
        .gap(5.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .bg(theme.panel_alt)
        .hover_bg(theme.row_hover)
        .border(1.0, theme.border)
        .focus_border(theme.accent)
        .radius(6.0)
        .focusable(0)
        .clickable()
        .child(icon_view(icons, icon, 13.0, theme.text))
        .child(prism_ui::elements::text(
            theme.text,
            theme.font_size,
            label_text,
        ))
}

/// Icon + label toggle button styled for the editor top toolbar.
pub fn toolbar_toggle_icon(
    icons: &IconSet,
    theme: &Theme,
    key: impl IntoNodeKey,
    icon: IconKind,
    label_text: &str,
    active: bool,
) -> ElementBox {
    let base_bg = if active {
        theme.accent
    } else {
        theme.panel_alt
    };
    let fg = if active { theme.on_accent } else { theme.text };
    row()
        .key(key)
        .padding(Edges::symmetric(9.0, 5.0))
        .gap(5.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .bg(base_bg)
        .hover_bg(if active {
            theme.accent
        } else {
            theme.row_hover
        })
        .border(1.0, if active { theme.accent } else { theme.border })
        .focus_border(theme.accent)
        .radius(6.0)
        .focusable(0)
        .toggleable(active)
        .child(icon_view(icons, icon, 13.0, fg))
        .child(prism_ui::elements::text(fg, theme.font_size, label_text))
}

/// Live performance telemetry displayed in the top toolbar pill when enabled.
#[derive(Clone, Copy, Debug, Default)]
pub struct ToolbarTelemetry {
    pub show: bool,
    pub fps: f32,
    pub cpu_ms: f32,
    pub gpu_ms: Option<f32>,
    pub editor_ui_ms: f32,
    pub simulation_paused: bool,
    pub show_grid: bool,
    pub show_gizmos: bool,
}

/// Read-only state rendered in the bottom editor status bar.
pub struct StatusBarInfo<'a> {
    pub status_message: Option<&'a str>,
    pub entity_count: usize,
    pub selected_name: Option<&'a str>,
    pub selected_id: u32,
    pub dirty: bool,
    pub ui_scale: f32,
    pub ui_scale_auto: bool,
}

/// Build the bottom editor status bar (`24px` height, `Theme` chrome & border tokens).
pub fn editor_status_bar(theme: &Theme, info: &StatusBarInfo<'_>) -> ElementBox {
    let msg = info.status_message.unwrap_or("Ready");
    let dirty_label = if info.dirty { "Modified *" } else { "Saved" };
    let sel_label = match info.selected_name {
        Some(name) => format!("Selected: {name} (#{})", info.selected_id),
        None => "No Selection".to_string(),
    };
    let scale_label = if info.ui_scale_auto {
        format!("Scale: Auto ({:.0}%)", info.ui_scale * 100.0)
    } else {
        format!("Scale: {:.0}%", info.ui_scale * 100.0)
    };

    row()
        .width(Length::Percent(100.0))
        .height(Length::Px(24.0))
        .padding(Edges::symmetric(10.0, 2.0))
        .gap(10.0)
        .align(Align::Center)
        .bg(theme.chrome)
        .child(prism_ui::elements::text(
            theme.text_soft,
            theme.font_size_small,
            msg,
        ))
        .child(spacer())
        .child(prism_ui::elements::text(
            theme.muted,
            theme.font_size_small,
            format!("Entities: {}", info.entity_count),
        ))
        .child(divider(true))
        .child(prism_ui::elements::text(
            theme.muted,
            theme.font_size_small,
            sel_label,
        ))
        .child(divider(true))
        .child(prism_ui::elements::text(
            if info.dirty {
                theme.accent
            } else {
                theme.muted
            },
            theme.font_size_small,
            dirty_label,
        ))
        .child(divider(true))
        .child(prism_ui::elements::text(
            theme.muted,
            theme.font_size_small,
            scale_label,
        ))
}

/// Build the top editor toolbar (gizmo selectors, play toggle, undo/redo, live telemetry).
pub fn editor_toolbar(
    icons: &IconSet,
    theme: &Theme,
    gizmo: GizmoMode,
    playing: bool,
    can_undo: bool,
    can_redo: bool,
    telemetry: ToolbarTelemetry,
) -> ElementBox {
    let mut bar = row()
        .height(Length::Px(36.0))
        .padding(Edges::symmetric(10.0, 4.0))
        .gap(6.0)
        .align(Align::Center)
        .bg(theme.panel)
        .child(prism_ui::elements::text(
            theme.text_strong,
            theme.font_size,
            "Prisma Editor",
        ))
        .child(divider(true))
        .child(
            toolbar_toggle_icon(
                icons,
                theme,
                "gizmo:translate",
                IconKind::Move,
                "W",
                gizmo == GizmoMode::Translate,
            )
            .tooltip("Translate (W)"),
        )
        .child(
            toolbar_toggle_icon(
                icons,
                theme,
                "gizmo:rotate",
                IconKind::Rotate,
                "E",
                gizmo == GizmoMode::Rotate,
            )
            .tooltip("Rotate (E)"),
        )
        .child(
            toolbar_toggle_icon(
                icons,
                theme,
                "gizmo:scale",
                IconKind::Scale,
                "R",
                gizmo == GizmoMode::Scale,
            )
            .tooltip("Scale (R)"),
        )
        .child(
            toggle_button("toolbar:grid", "Grid", telemetry.show_grid)
                .tooltip("Toggle viewport grid"),
        )
        .child(
            toggle_button("toolbar:gizmos", "Gizmos", telemetry.show_gizmos)
                .tooltip("Toggle scene gizmos"),
        )
        .child(spacer())
        .child(
            toolbar_toggle_icon(
                icons,
                theme,
                "toolbar:play",
                if playing {
                    IconKind::Stop
                } else {
                    IconKind::Play
                },
                if playing { "Stop" } else { "Play" },
                playing,
            )
            .tooltip(if playing {
                "Stop simulation"
            } else {
                "Play simulation"
            }),
        )
        .child(
            toggle_button(
                "toolbar:pause_sim",
                if telemetry.simulation_paused {
                    "Resume"
                } else {
                    "Pause"
                },
                telemetry.simulation_paused,
            )
            .tooltip("Pause / Resume engine simulation"),
        )
        .child(button("toolbar:step_sim", "Step").tooltip("Step engine simulation by 1 frame"))
        .child(
            toolbar_button_icon(
                icons,
                theme,
                "toolbar:undo",
                IconKind::Undo,
                if can_undo { "Undo" } else { "Undo (0)" },
            )
            .tooltip("Undo (Ctrl+Z)"),
        )
        .child(
            toolbar_button_icon(
                icons,
                theme,
                "toolbar:redo",
                IconKind::Redo,
                if can_redo { "Redo" } else { "Redo (0)" },
            )
            .tooltip("Redo (Ctrl+Y)"),
        );
    if telemetry.show {
        let gpu_text = telemetry
            .gpu_ms
            .map(|ms| format!("GPU {ms:.1}ms"))
            .unwrap_or_else(|| "GPU n/a".to_string());
        let sim_tag = if telemetry.simulation_paused {
            " · PAUSED"
        } else {
            ""
        };
        let label = format!(
            "{:.0} FPS · CPU {:.1}ms · {gpu_text} · UI {:.2}ms{sim_tag}",
            telemetry.fps, telemetry.cpu_ms, telemetry.editor_ui_ms
        );
        bar = bar.child(divider(true)).child(
            row()
                .key("toolbar:open_debug_stats")
                .padding(Edges::symmetric(9.0, 4.0))
                .gap(6.0)
                .align(Align::Center)
                .bg(theme.panel_alt)
                .hover_bg(theme.row_hover)
                .border(1.0, theme.border_subtle)
                .radius(6.0)
                .clickable()
                .tooltip("Open Debug Stats window")
                .child(prism_ui::elements::text(
                    theme.text_soft,
                    theme.font_size_small,
                    label,
                )),
        );
    }
    bar.child(
        toggle_button("toolbar:stats_toggle", "Stats", telemetry.show)
            .tooltip("Toggle live FPS/CPU/GPU readout"),
    )
}

/// Translate toolbar widget actions into [`EditorCommand`]s.
pub fn toolbar_action_to_command(action: &UiAction) -> Option<EditorCommand> {
    match action {
        UiAction::Toggled { key, value } => {
            if *key == "toolbar:play".into_node_key() {
                Some(EditorCommand::SetPlaying(*value))
            } else if *key == "gizmo:translate".into_node_key() {
                Some(EditorCommand::SetGizmoMode(GizmoMode::Translate))
            } else if *key == "gizmo:rotate".into_node_key() {
                Some(EditorCommand::SetGizmoMode(GizmoMode::Rotate))
            } else if *key == "gizmo:scale".into_node_key() {
                Some(EditorCommand::SetGizmoMode(GizmoMode::Scale))
            } else {
                None
            }
        }
        UiAction::Clicked(key) => {
            if *key == "toolbar:undo".into_node_key() {
                Some(EditorCommand::Undo)
            } else if *key == "toolbar:redo".into_node_key() {
                Some(EditorCommand::Redo)
            } else if *key == "toolbar:pause_sim".into_node_key() {
                Some(EditorCommand::ToggleProjectPause)
            } else if *key == "toolbar:step_sim".into_node_key() {
                Some(EditorCommand::StepProjectFrame)
            } else if *key == "toolbar:grid".into_node_key() {
                Some(EditorCommand::ToggleGrid)
            } else if *key == "toolbar:gizmos".into_node_key() {
                Some(EditorCommand::ToggleGizmos)
            } else if *key == "toolbar:stats_toggle".into_node_key() {
                Some(EditorCommand::ToggleToolbarStats)
            } else if *key == "toolbar:open_debug_stats".into_node_key() {
                Some(EditorCommand::OpenWindow(WindowId::from("debug_stats")))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;

    #[test]
    fn collapsible_section_hides_children_when_collapsed() {
        let mut tree = UiTree::new();
        tree.begin_frame();
        {
            let mut ui = UiContext::new(&mut tree);
            ui.mount(collapsible_section(
                &Theme::dark(),
                "sec:test",
                "Transform",
                false,
                vec![label("hidden_child")],
            ));
        }
        tree.compute_layout(Vec2::new(300.0, 200.0));
        let mut list = UiDrawList::default();
        tree.build_draw_list(&mut list);
        assert!(list
            .commands
            .iter()
            .any(|c| matches!(c, UiDrawCommand::Text { content, .. } if content == "> Transform")));
        assert!(!list.commands.iter().any(
            |c| matches!(c, UiDrawCommand::Text { content, .. } if content == "hidden_child")
        ));
    }

    #[test]
    fn asset_picker_and_confirm_dialog_mount_expected_keys() {
        let theme = Theme::dark();
        let mut tree = UiTree::new();
        tree.begin_frame();
        {
            let mut ui = UiContext::new(&mut tree);
            ui.mount(
                col()
                    .child(asset_picker("pick:mesh", "Mesh", None, &theme))
                    .child(confirm_dialog(
                        "del",
                        "Delete Entity",
                        "Are you sure?",
                        "Delete",
                        "Cancel",
                        &theme,
                    )),
            );
        }
        tree.compute_layout(Vec2::new(400.0, 300.0));
        assert!(tree.node_by_key("pick:mesh".into_node_key()).is_some());
        assert!(tree
            .node_by_key(("del", "confirm").into_node_key())
            .is_some());
        assert!(tree
            .node_by_key(("del", "cancel").into_node_key())
            .is_some());
    }
}
