//! 3D/2D scene viewport panel.

use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::panels::{DockZone, EditorPanel, PanelViewCtx};
use crate::state::GizmoMode;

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
            label("PLAYING")
        } else {
            muted_label("EDIT")
        };
        let res_label = format!(
            "{}x{}",
            ctx.viewport_size.x.max(0.0) as u32,
            ctx.viewport_size.y.max(0.0) as u32
        );
        let hud = row()
            .width(Length::Percent(100.0))
            .height(Length::Px(26.0))
            .padding(Edges::symmetric(8.0, 2.0))
            .gap(6.0)
            .align(Align::Center)
            .bg(ctx.theme.panel)
            .child(
                toggle_button(
                    "viewport:gizmo_move",
                    "W: Move",
                    gizmo == GizmoMode::Translate,
                )
                .height(Length::Px(20.0))
                .tooltip("Move tool (W)"),
            )
            .child(
                toggle_button(
                    "viewport:gizmo_rotate",
                    "E: Rotate",
                    gizmo == GizmoMode::Rotate,
                )
                .height(Length::Px(20.0))
                .tooltip("Rotate tool (E)"),
            )
            .child(
                toggle_button(
                    "viewport:gizmo_scale",
                    "R: Scale",
                    gizmo == GizmoMode::Scale,
                )
                .height(Length::Px(20.0))
                .tooltip("Scale tool (R)"),
            )
            .child(divider(true))
            .child(
                toggle_button("viewport:grid", "Grid", ctx.session.show_grid)
                    .height(Length::Px(20.0))
                    .tooltip("Toggle viewport grid (G)"),
            )
            .child(
                toggle_button("viewport:gizmos", "Gizmos", ctx.session.show_gizmos)
                    .height(Length::Px(20.0))
                    .tooltip("Toggle scene gizmos"),
            )
            .child(spacer())
            .child(state_badge)
            .child(muted_label(res_label));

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
