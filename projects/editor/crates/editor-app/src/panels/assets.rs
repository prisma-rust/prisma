//! Project asset browser panel.

use prism_ui::prelude::*;

use crate::commands::EditorCommand;
use crate::panels::{DockZone, EditorPanel, PanelViewCtx};
use crate::widgets::{panel_shell, search_bar};

/// Whether `path` is a source/shader file that should open in the external IDE on click.
pub fn is_code_asset(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".rs")
        || lower.ends_with(".slang")
        || lower.ends_with(".toml")
        || lower.ends_with(".wgsl")
}

pub struct AssetsPanel;

impl EditorPanel for AssetsPanel {
    fn id(&self) -> &'static str {
        "assets"
    }

    fn title_key(&self) -> &'static str {
        "window.assets"
    }

    fn default_dock(&self) -> DockZone {
        DockZone::CenterBottom
    }

    fn view(&self, ctx: &PanelViewCtx, ui: &mut UiContext) {
        let query = ctx.session.asset_search_query.trim().to_ascii_lowercase();
        let filtered: Vec<(usize, String)> = ctx
            .doc
            .assets
            .iter()
            .enumerate()
            .filter(|(_, path)| query.is_empty() || path.to_ascii_lowercase().contains(&query))
            .map(|(idx, path)| (idx, path.clone()))
            .collect();
        ui.mount(
            panel_shell("ASSETS", 8.0, 4.0)
                .child(search_bar(
                    "assets:search",
                    &ctx.session.asset_search_query,
                    "Filter assets...",
                ))
                .child(virtual_list(
                    "assets:list",
                    filtered.len(),
                    22.0,
                    100.0,
                    0.0,
                    move |row_idx| {
                        let (orig_idx, ref path) = filtered[row_idx];
                        let btn = button(("asset", orig_idx as u32), path.clone());
                        if is_code_asset(path) {
                            btn.tooltip("Click to open in configured IDE")
                        } else {
                            btn
                        }
                    },
                )),
        );
    }

    fn handle_action(
        &mut self,
        action: &UiAction,
        ctx: &PanelViewCtx,
        cmds: &mut Vec<EditorCommand>,
    ) {
        match action {
            UiAction::TextChanged { key, text } if *key == "assets:search".into_node_key() => {
                cmds.push(EditorCommand::SetAssetSearchQuery(text.clone()));
            }
            UiAction::Clicked(key) => {
                for (idx, path) in ctx.doc.assets.iter().enumerate() {
                    if *key == ("asset", idx as u32).into_node_key() && is_code_asset(path) {
                        cmds.push(EditorCommand::OpenInIde {
                            path: path.clone(),
                            line: None,
                        });
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}
