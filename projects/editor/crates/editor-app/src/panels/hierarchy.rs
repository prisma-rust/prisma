//! Scene hierarchy tree panel with search filtering and entity selection.

use prism_ui::prelude::*;

use crate::commands::{DocCommand, EditorCommand};
use crate::panels::{DockZone, EditorPanel, PanelViewCtx};
use crate::widgets::{entity_row, panel_shell, search_bar};

pub struct HierarchyPanel;

impl EditorPanel for HierarchyPanel {
    fn id(&self) -> &'static str {
        "hierarchy"
    }

    fn title_key(&self) -> &'static str {
        "window.hierarchy"
    }

    fn default_dock(&self) -> DockZone {
        DockZone::Left
    }

    fn view(&self, ctx: &PanelViewCtx, ui: &mut UiContext) {
        let query = ctx.session.search_query.clone();
        let selected = ctx.doc.selected_entity;
        let hierarchy = ctx.doc.visible_hierarchy_rows(&query);
        let tree_meta: Vec<(u32, bool, bool)> = hierarchy
            .iter()
            .map(|(id, _, has_c, exp, _)| (*id, *has_c, *exp))
            .collect();
        let tree_depths: Vec<u16> = hierarchy.iter().map(|(_, d, _, _, _)| *d).collect();
        let tree_names: Vec<(u32, String)> = hierarchy
            .iter()
            .map(|(id, _, _, _, name)| (*id, name.clone()))
            .collect();

        let mut action_row = row()
            .gap(6.0)
            .height(Length::Px(26.0))
            .align(Align::Center)
            .child(button("hierarchy:add", "+ New").height(Length::Px(22.0)))
            .child(button("hierarchy:dup", "Dup").height(Length::Px(22.0)))
            .child(button("hierarchy:del", "Del").height(Length::Px(22.0)));
        if !query.is_empty() {
            action_row = action_row
                .child(button("hierarchy:clear_search", "Clear").height(Length::Px(22.0)));
        }

        ui.mount(
            panel_shell("HIERARCHY", 8.0, 6.0)
                .child(action_row)
                .child(search_bar("hierarchy:search", query, "Filter..."))
                .child(tree_view(
                    "hierarchy:tree",
                    tree_meta,
                    tree_depths,
                    24.0,
                    (ctx.viewport_size.y - 220.0).max(120.0),
                    0.0,
                    move |idx| {
                        let (id, ref name) = tree_names[idx];
                        entity_row(id, name.clone(), id == selected)
                    },
                )),
        );
    }

    fn handle_action(
        &mut self,
        action: &UiAction,
        ctx: &PanelViewCtx,
        out: &mut Vec<EditorCommand>,
    ) {
        match action {
            UiAction::Clicked(key) if *key == "hierarchy:add".into_node_key() => {
                let id = ctx.doc.next_entity_id();
                out.push(EditorCommand::Doc(DocCommand::CreateEntity {
                    id,
                    name: format!("Entity_{id}"),
                    parent: Some(1),
                }));
            }
            UiAction::Clicked(key) if *key == "hierarchy:dup".into_node_key() => {
                out.push(EditorCommand::DuplicateSelected);
            }
            UiAction::Clicked(key) if *key == "hierarchy:del".into_node_key() => {
                out.push(EditorCommand::DeleteSelected);
            }
            UiAction::Clicked(key) if *key == "hierarchy:clear_search".into_node_key() => {
                out.push(EditorCommand::SetSearchQuery(String::new()));
            }
            UiAction::TextChanged { key, text } if *key == "hierarchy:search".into_node_key() => {
                out.push(EditorCommand::SetSearchQuery(text.clone()));
            }
            UiAction::Toggled { key, value } => {
                for ent in &ctx.doc.entities {
                    if *key == ("tree_exp", ent.id).into_node_key() {
                        out.push(EditorCommand::SetEntityExpanded {
                            id: ent.id,
                            expanded: *value,
                        });
                    } else if *key == ("entity", ent.id).into_node_key() {
                        out.push(EditorCommand::SelectEntity(ent.id));
                    }
                }
            }
            _ => {}
        }
    }
}
