//! 3D/2D scene viewport panel.

use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::panels::{DockZone, EditorPanel, PanelViewCtx};
use crate::state::GizmoMode;
use crate::widgets::{compact_toggle, panel_toolbar_row};

pub struct ViewportPanel;

impl EditorPanel for ViewportPanel {
    fn id(&self) -> &'static str {
        "scene"
    }

    fn title_key(&self) -> &'static str {
        "window.scene"
    }

    fn default_dock(&self) -> DockZone {
        DockZone::CenterTop
    }

    fn closable(&self) -> bool {
        false
    }

    fn view(&self, ctx: &PanelViewCtx, ui: &mut UiContext) {
        let gizmo = ctx.session.gizmo_mode;
        let state_badge = if ctx.session.playing {
            prism_ui::elements::text(ctx.theme.accent, ctx.theme.font_size_small, "PLAYING")
        } else {
            prism_ui::elements::text(ctx.theme.muted, ctx.theme.font_size_small, "EDIT")
        };
        let res_label = format!(
            "{}x{}",
            ctx.viewport_size.x.max(0.0) as u32,
            ctx.viewport_size.y.max(0.0) as u32
        );
        let hud = panel_toolbar_row()
            .padding(Edges::symmetric(8.0, 2.0))
            .bg(ctx.theme.panel_alt)
            .child(
                compact_toggle(
                    "viewport:gizmo_move",
                    "W: Move",
                    gizmo == GizmoMode::Translate,
                )
                .tooltip("Move tool (W)"),
            )
            .child(
                compact_toggle(
                    "viewport:gizmo_rotate",
                    "E: Rotate",
                    gizmo == GizmoMode::Rotate,
                )
                .tooltip("Rotate tool (E)"),
            )
            .child(
                compact_toggle(
                    "viewport:gizmo_scale",
                    "R: Scale",
                    gizmo == GizmoMode::Scale,
                )
                .tooltip("Scale tool (R)"),
            )
            .child(divider(true))
            .child(
                compact_toggle("viewport:grid", "Grid", ctx.session.show_grid)
                    .tooltip("Toggle viewport grid (G)"),
            )
            .child(
                compact_toggle("viewport:gizmos", "Gizmos", ctx.session.show_gizmos)
                    .tooltip("Toggle scene gizmos"),
            )
            .child(spacer())
            .child(state_badge)
            .child(prism_ui::elements::text(
                ctx.theme.muted,
                ctx.theme.font_size_small,
                res_label,
            ));

        ui.mount(
            col()
                .width(Length::Percent(100.0))
                .height(Length::Percent(100.0))
                .child(hud)
                .child(divider(false))
                .child(
                    viewport(UiTextureId(0))
                        .width(Length::Percent(100.0))
                        .grow(1.0),
                ),
        );
    }

    fn handle_action(
        &mut self,
        action: &UiAction,
        _ctx: &PanelViewCtx,
        out: &mut Vec<EditorCommand>,
    ) {
        if let UiAction::Clicked(key) = action {
            if *key == "viewport:gizmo_move".into_node_key() {
                out.push(EditorCommand::SetGizmoMode(GizmoMode::Translate));
            } else if *key == "viewport:gizmo_rotate".into_node_key() {
                out.push(EditorCommand::SetGizmoMode(GizmoMode::Rotate));
            } else if *key == "viewport:gizmo_scale".into_node_key() {
                out.push(EditorCommand::SetGizmoMode(GizmoMode::Scale));
            } else if *key == "viewport:grid".into_node_key() {
                out.push(EditorCommand::ToggleGrid);
            } else if *key == "viewport:gizmos".into_node_key() {
                out.push(EditorCommand::ToggleGizmos);
            }
        }
    }
}
