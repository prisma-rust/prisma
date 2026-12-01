//! Schema-driven entity inspector panel.

use prism_ui::prelude::*;
use serde_json::json;

use crate::commands::{DocCommand, EditorCommand};
use crate::inspector::{build_inspector_ui, field_node_key, FieldEdit};
use crate::panels::{DockZone, EditorPanel, PanelViewCtx};
use crate::widgets::themed_panel_shell;

pub struct InspectorPanel;

impl EditorPanel for InspectorPanel {
    fn id(&self) -> &'static str {
        "inspector"
    }

    fn title_key(&self) -> &'static str {
        "window.inspector"
    }

    fn default_dock(&self) -> DockZone {
        DockZone::Right
    }

    fn view(&self, ctx: &PanelViewCtx, ui: &mut UiContext) {
        let selected = ctx.doc.selected_entity;
        let (title, body) = match ctx.doc.selected_entity_ref() {
            Some(ent) => (
                format!("INSPECTOR · {} (#{selected})", ent.name),
                col()
                    .gap(8.0)
                    .child(
                        row()
                            .gap(8.0)
                            .height(Length::Px(28.0))
                            .align(Align::Center)
                            .child(muted_label("Name"))
                            .child(
                                text_field("inspector:rename", &ent.name, "Entity name...")
                                    .width(Length::Grow(1.0)),
                            ),
                    )
                    .child(build_inspector_ui(
                        ctx.theme,
                        &ctx.doc.schema,
                        ent.id,
                        &ent.components,
                    )),
            ),
            None => (
                "INSPECTOR".to_string(),
                col().gap(8.0).child(muted_label("No entity selected")),
            ),
        };

        ui.mount(themed_panel_shell(ctx.theme, title).child(body));
    }

    fn handle_action(
        &mut self,
        action: &UiAction,
        ctx: &PanelViewCtx,
        out: &mut Vec<EditorCommand>,
    ) {
        match action {
            UiAction::TextChanged { key, text } if *key == "inspector:rename".into_node_key() => {
                if let Some(ent) = ctx.doc.selected_entity_ref() {
                    if !text.is_empty() && *text != ent.name {
                        out.push(EditorCommand::Doc(DocCommand::RenameEntity {
                            id: ent.id,
                            old_name: ent.name.clone(),
                            new_name: text.clone(),
                        }));
                    }
                }
            }
            UiAction::ValueChanged { key, value } => {
                if let Some((comp, field, axis)) = find_matching_field(ctx, *key) {
                    out.push(EditorCommand::PreviewField {
                        entity_id: ctx.doc.selected_entity,
                        component: comp,
                        field,
                        axis,
                        value: json!(*value),
                    });
                }
            }
            UiAction::ValueCommitted { key, old, new } => {
                if let Some((comp, field, axis)) = find_matching_field(ctx, *key) {
                    out.push(EditorCommand::Doc(DocCommand::SetField(FieldEdit {
                        entity_id: ctx.doc.selected_entity,
                        component: comp,
                        field,
                        axis,
                        old_value: json!(*old),
                        new_value: json!(*new),
                    })));
                }
            }
            _ => {}
        }
    }
}

fn find_matching_field(
    ctx: &PanelViewCtx,
    key: NodeKey,
) -> Option<(String, String, Option<usize>)> {
    let selected = ctx.doc.selected_entity;
    let ent = ctx.doc.selected_entity_ref()?;
    for comp_name in ent.components.keys() {
        let Some(ts) = ctx.doc.schema.type_by_name(comp_name) else {
            continue;
        };
        for field in &ts.fields {
            if key == field_node_key(selected, comp_name, &field.name, None) {
                return Some((comp_name.clone(), field.name.clone(), None));
            }
            for axis in 0..3 {
                if key == field_node_key(selected, comp_name, &field.name, Some(axis)) {
                    return Some((comp_name.clone(), field.name.clone(), Some(axis)));
                }
            }
        }
    }
    None
}
