//! Placeholder panel builders for additional editor tool windows.

use prism_ui::elements::text;
use prism_ui::prelude::*;

use crate::commands::{EditorCommand, LayoutPreset};
use crate::i18n::EditorI18n;
use crate::panels::frame_debugger::{
    build_frame_debugger_body, handle_frame_debugger_action, FrameDebuggerState,
};
use crate::panels::profiler::{build_profiler_body, handle_profiler_action, ProfilerState};
use crate::panels::PanelRegistry;
use crate::project::toolchain::{ExternalToolsConfig, ToolProbe};
use crate::state::EditorSession;
use crate::widgets::{
    compact_button, compact_toggle, info_row, panel_toolbar_row, themed_panel_shell as panel_shell,
};

/// Tool windows that are not contributed by the panel registry.
pub const TOOL_WINDOWS: &[(&str, &str)] = &[
    ("console", "window.console"),
    ("game", "window.game"),
    ("profiler", "window.profiler"),
    ("frame_debugger", "window.frame_debugger"),
    ("debug_stats", "window.debug_stats"),
    ("lighting", "window.lighting"),
    ("audio_mixer", "window.audio_mixer"),
    ("animation", "window.animation"),
    ("package_manager", "window.package_manager"),
    ("project_settings", "window.project_settings"),
    ("build_settings", "window.build_settings"),
];

/// Register every tool window's metadata so menus and the dock can address it.
pub fn register_tool_windows(layout: &mut WindowLayout, i18n: &EditorI18n) {
    for (id, title_key) in TOOL_WINDOWS {
        layout.register_window(EditorWindowMeta::new(*id, i18n.t(title_key)).with_closable(true));
    }
}

/// Refresh tool window titles after a locale change.
pub fn sync_tool_window_titles(layout: &mut WindowLayout, i18n: &EditorI18n) {
    for (id, title_key) in TOOL_WINDOWS {
        if let Some(meta) = layout.windows.get_mut(&WindowId::from(*id)) {
            meta.title = i18n.t(title_key).to_string();
        }
    }
}

/// Build the default panel layout plus one of the saved arrangement presets.
pub fn build_layout(
    preset: LayoutPreset,
    panels: &PanelRegistry,
    i18n: &EditorI18n,
    about_close_key: NodeKey,
) -> WindowLayout {
    let mut layout = panels.build_default_layout(i18n, about_close_key);
    register_tool_windows(&mut layout, i18n);
    match preset {
        LayoutPreset::Default => {}
        LayoutPreset::Wide => layout.main_root = wide_root(&mut layout),
        LayoutPreset::Tall => layout.main_root = tall_root(&mut layout),
    }
    layout
}

fn wide_root(layout: &mut WindowLayout) -> DockNode {
    let scene_area = layout.alloc_area_id();
    let side_area = layout.alloc_area_id();
    let bottom_area = layout.alloc_area_id();
    let v_split = layout.alloc_split_id();
    let h_split = layout.alloc_split_id();
    DockNode::Split(SplitView {
        id: h_split,
        axis: SplitAxis::Horizontal,
        ratio: 0.74,
        first: Box::new(DockNode::Split(SplitView {
            id: v_split,
            axis: SplitAxis::Vertical,
            ratio: 0.78,
            first: Box::new(DockNode::Area(DockArea::new(
                scene_area,
                vec!["scene".into(), "game".into()],
            ))),
            second: Box::new(DockNode::Area(DockArea::new(
                bottom_area,
                vec!["assets".into(), "console".into()],
            ))),
        })),
        second: Box::new(DockNode::Area(DockArea::new(
            side_area,
            vec!["inspector".into(), "hierarchy".into()],
        ))),
    })
}

fn tall_root(layout: &mut WindowLayout) -> DockNode {
    let scene_area = layout.alloc_area_id();
    let mid_area = layout.alloc_area_id();
    let inspector_area = layout.alloc_area_id();
    let h_split_1 = layout.alloc_split_id();
    let h_split_2 = layout.alloc_split_id();
    DockNode::Split(SplitView {
        id: h_split_1,
        axis: SplitAxis::Horizontal,
        ratio: 0.54,
        first: Box::new(DockNode::Area(DockArea::new(
            scene_area,
            vec!["scene".into(), "game".into()],
        ))),
        second: Box::new(DockNode::Split(SplitView {
            id: h_split_2,
            axis: SplitAxis::Horizontal,
            ratio: 0.45,
            first: Box::new(DockNode::Area(DockArea::new(
                mid_area,
                vec!["hierarchy".into(), "assets".into(), "console".into()],
            ))),
            second: Box::new(DockNode::Area(DockArea::new(
                inspector_area,
                vec!["inspector".into()],
            ))),
        })),
    })
}

/// Live External Tools state rendered inside the Project Settings window.
pub struct ProjectSettingsCtx<'a> {
    pub toolchain: &'a ExternalToolsConfig,
    pub rustc_probe: &'a ToolProbe,
    pub slangc_probe: &'a ToolProbe,
    pub ide_probe: &'a ToolProbe,
    pub status_message: Option<&'a str>,
}

/// Read-only context passed to secondary tool windows.
pub struct ToolWindowCtx<'a> {
    pub settings: Option<&'a ProjectSettingsCtx<'a>>,
    pub session: &'a EditorSession,
    pub profiler: &'a ProfilerState,
    pub frame_debugger: &'a FrameDebuggerState,
    pub simulation_paused: bool,
}

/// Render a tool window body for `window_id` if it is one of the
/// secondary tool panels; returns `None` for core panels handled by the registry.
pub fn build_tool_window(
    window_id: &str,
    theme: &Theme,
    i18n: &EditorI18n,
    ctx: &ToolWindowCtx<'_>,
) -> Option<ElementBox> {
    match window_id {
        "console" => Some(build_console(theme, i18n, ctx.session)),
        "game" => Some(build_game(theme, i18n)),
        "profiler" => Some(build_profiler_body(
            theme,
            i18n.t("window.profiler"),
            ctx.profiler,
            ctx.frame_debugger.report.as_ref(),
            ctx.simulation_paused,
        )),
        "frame_debugger" => Some(build_frame_debugger_body(
            theme,
            i18n.t("window.frame_debugger"),
            ctx.frame_debugger,
            ctx.simulation_paused,
        )),
        "debug_stats" => Some(build_debug_stats(theme, i18n, ctx)),
        "lighting" => Some(build_lighting(theme, i18n)),
        "audio_mixer" => Some(build_audio_mixer(theme, i18n)),
        "animation" => Some(build_animation(theme, i18n)),
        "package_manager" => Some(build_package_manager(theme, i18n)),
        "project_settings" => Some(build_project_settings(theme, i18n, ctx.settings)),
        "build_settings" => Some(build_build_settings(theme, i18n, ctx.settings)),
        _ => None,
    }
}

/// Translate tool window UI actions into [`EditorCommand`]s.
pub fn handle_tool_window_action(
    action: &UiAction,
    profiler: &ProfilerState,
    frame_debugger: &FrameDebuggerState,
    cmds: &mut Vec<EditorCommand>,
) -> bool {
    if handle_profiler_action(action, profiler, cmds)
        || handle_frame_debugger_action(action, frame_debugger, cmds)
    {
        return true;
    }
    match action {
        UiAction::TextChanged { key, text } => {
            if *key == "settings:rustc_path".into_node_key() {
                cmds.push(EditorCommand::SetToolchainRustc(text.clone()));
                return true;
            }
            if *key == "settings:slangc_path".into_node_key() {
                cmds.push(EditorCommand::SetToolchainSlangc(text.clone()));
                return true;
            }
            if *key == "settings:ide_path".into_node_key() {
                cmds.push(EditorCommand::SetIdePath(text.clone()));
                return true;
            }
            if *key == "settings:ide_args".into_node_key() {
                cmds.push(EditorCommand::SetIdeArgs(text.clone()));
                return true;
            }
            false
        }
        UiAction::Clicked(key) => {
            if *key == "settings:rustc_reset".into_node_key() {
                cmds.push(EditorCommand::SetToolchainRustc(String::new()));
                return true;
            }
            if *key == "settings:slangc_reset".into_node_key() {
                cmds.push(EditorCommand::SetToolchainSlangc(String::new()));
                return true;
            }
            if *key == "settings:ide_kind".into_node_key() {
                cmds.push(EditorCommand::CycleIdeKind);
                return true;
            }
            if *key == "settings:probe".into_node_key() {
                cmds.push(EditorCommand::RefreshToolProbes);
                return true;
            }
            if *key == "settings:hr_code".into_node_key() {
                cmds.push(EditorCommand::ToggleHotReloadCode);
                return true;
            }
            if *key == "settings:hr_assets".into_node_key() {
                cmds.push(EditorCommand::ToggleHotReloadAssets);
                return true;
            }
            if *key == "settings:hr_shaders".into_node_key() {
                cmds.push(EditorCommand::ToggleHotReloadShaders);
                return true;
            }
            if *key == "build:run".into_node_key() {
                cmds.push(EditorCommand::BuildProjectBinary);
                return true;
            }
            if *key == "build:reload_code".into_node_key() {
                cmds.push(EditorCommand::HotReloadCode);
                return true;
            }
            if *key == "build:reload_assets".into_node_key() {
                cmds.push(EditorCommand::HotReloadAssets);
                return true;
            }
            if *key == "build:reload_shaders".into_node_key() {
                cmds.push(EditorCommand::HotReloadShaders);
                return true;
            }
            if *key == "dbg:open_profiler".into_node_key() {
                cmds.push(EditorCommand::OpenWindow(WindowId::from("profiler")));
                return true;
            }
            if *key == "dbg:open_frame_debugger".into_node_key() {
                cmds.push(EditorCommand::OpenWindow(WindowId::from("frame_debugger")));
                return true;
            }
            if *key == "console:clear".into_node_key() {
                cmds.push(EditorCommand::ConsoleClear);
                return true;
            }
            if *key == "console:info".into_node_key() {
                cmds.push(EditorCommand::ConsoleToggleInfo);
                return true;
            }
            if *key == "console:warn".into_node_key() {
                cmds.push(EditorCommand::ConsoleToggleWarn);
                return true;
            }
            if *key == "console:error".into_node_key() {
                cmds.push(EditorCommand::ConsoleToggleError);
                return true;
            }
            false
        }
        _ => false,
    }
}

fn build_console(theme: &Theme, i18n: &EditorI18n, session: &EditorSession) -> ElementBox {
    let info_count = session.console_logs.iter().filter(|(l, _)| *l == 0).count();
    let warn_count = session.console_logs.iter().filter(|(l, _)| *l == 1).count();
    let error_count = session.console_logs.iter().filter(|(l, _)| *l == 2).count();

    let mut list = col()
        .width(Length::Percent(100.0))
        .grow(1.0)
        .gap(4.0)
        .scrollable(true, false, glam::Vec2::new(0.0, 220.0));
    for (level, msg) in &session.console_logs {
        let show = match *level {
            0 => session.console_show_info,
            1 => session.console_show_warn,
            _ => session.console_show_error,
        };
        if !show {
            continue;
        }
        let tag = match *level {
            0 => "Info",
            1 => "Warn",
            _ => "Error",
        };
        list = list.child(info_row(theme, tag, msg));
    }

    panel_shell(theme, i18n.t("window.console"))
        .child(
            panel_toolbar_row()
                .child(compact_button("console:clear", "Clear"))
                .child(compact_toggle(
                    "console:info",
                    format!("Info ({info_count})"),
                    session.console_show_info,
                ))
                .child(compact_toggle(
                    "console:warn",
                    format!("Warn ({warn_count})"),
                    session.console_show_warn,
                ))
                .child(compact_toggle(
                    "console:error",
                    format!("Error ({error_count})"),
                    session.console_show_error,
                )),
        )
        .child(list)
}

fn build_game(theme: &Theme, i18n: &EditorI18n) -> ElementBox {
    panel_shell(theme, i18n.t("window.game"))
        .child(
            row()
                .gap(8.0)
                .align(Align::Center)
                .child(text(
                    theme.text_soft,
                    theme.font_size_small,
                    "16:9 (1280x720)",
                ))
                .child(text(theme.muted, theme.font_size_small, "Scale 1.0x")),
        )
        .child(
            col()
                .width(Length::Percent(100.0))
                .grow(1.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .radius(6.0)
                .border(1.0, theme.border_subtle)
                .bg(theme.bg)
                .child(text(theme.muted, theme.font_size, "MainCamera Preview")),
        )
}

fn build_debug_stats(theme: &Theme, i18n: &EditorI18n, ctx: &ToolWindowCtx<'_>) -> ElementBox {
    let stats = &ctx.profiler.latest_stats;
    let ed = &ctx.profiler.latest_editor;
    let gpu_str = stats
        .gpu_timings
        .as_ref()
        .filter(|g| g.supported)
        .map(|g| {
            format!(
                "{:.2} ms (passes {:.2} ms)",
                g.frame_or_total_ms(),
                g.total_ms
            )
        })
        .unwrap_or_else(|| "n/a".to_string());
    let rss_str = ctx
        .profiler
        .memory
        .process_rss_bytes
        .map(|b| format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)))
        .unwrap_or_else(|| "n/a".to_string());

    panel_shell(theme, i18n.t("window.debug_stats"))
        .child(info_row(
            theme,
            "FPS / CPU Frame",
            &format!("{:.0} FPS · {:.2} ms", stats.fps, stats.frame_time_ms),
        ))
        .child(info_row(theme, "GPU Frame", &gpu_str))
        .child(info_row(
            theme,
            "Editor UI Tick",
            &format!(
                "{:.2} ms ({} nodes · {} cmds)",
                ed.tick_ms, ed.ui_nodes, ed.draw_commands
            ),
        ))
        .child(info_row(theme, "Process RSS", &rss_str))
        .child(info_row(
            theme,
            "Simulation",
            if ctx.simulation_paused {
                "Paused (Engine)"
            } else {
                "Running"
            },
        ))
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .child(toggle_button(
                    "prof:pause_sim",
                    if ctx.simulation_paused {
                        "Resume"
                    } else {
                        "Pause"
                    },
                    ctx.simulation_paused,
                ))
                .child(button("prof:step_sim", "Step"))
                .child(button("dbg:open_profiler", "Profiler"))
                .child(button("dbg:open_frame_debugger", "Frame Debugger")),
        )
}

fn build_lighting(theme: &Theme, i18n: &EditorI18n) -> ElementBox {
    panel_shell(theme, i18n.t("window.lighting"))
        .child(info_row(theme, "Skybox Material", "Procedural Sky"))
        .child(info_row(theme, "Sun Source", "SunLight"))
        .child(info_row(theme, "GI Mode", "SHaRC + ReSTIR"))
        .child(info_row(theme, "Ambient Intensity", "1.00"))
        .child(info_row(theme, "Fog", "Disabled"))
}

fn build_audio_mixer(theme: &Theme, i18n: &EditorI18n) -> ElementBox {
    panel_shell(theme, i18n.t("window.audio_mixer"))
        .child(info_row(theme, "Master", "0.0 dB"))
        .child(info_row(theme, "Music", "-3.5 dB"))
        .child(info_row(theme, "SFX", "-1.2 dB"))
        .child(info_row(theme, "Ambience", "-6.0 dB"))
}

fn build_animation(theme: &Theme, i18n: &EditorI18n) -> ElementBox {
    panel_shell(theme, i18n.t("window.animation"))
        .child(
            row()
                .gap(6.0)
                .child(button("anim:play", "Preview"))
                .child(text(
                    theme.text_soft,
                    theme.font_size_small,
                    "00:00.00 / 00:02.50",
                )),
        )
        .child(info_row(theme, "LocalTransform.position", "0 -> 60 frames"))
        .child(info_row(theme, "LocalTransform.rotation", "0 -> 60 frames"))
}

fn build_package_manager(theme: &Theme, i18n: &EditorI18n) -> ElementBox {
    panel_shell(theme, i18n.t("window.package_manager"))
        .child(info_row(theme, "prism-render", "0.1.0 (Installed)"))
        .child(info_row(theme, "prism-physics", "0.1.0 (Installed)"))
        .child(info_row(theme, "prism-audio", "0.1.0 (Installed)"))
        .child(info_row(theme, "prism-ui", "0.1.0 (Installed)"))
}

fn build_project_settings(
    theme: &Theme,
    i18n: &EditorI18n,
    settings_ctx: Option<&ProjectSettingsCtx<'_>>,
) -> ElementBox {
    let mut root = panel_shell(theme, i18n.t("window.project_settings"));
    let Some(ctx) = settings_ctx else {
        return root
            .child(info_row(theme, "Graphics Backend", "Vulkan 1.3"))
            .child(info_row(theme, "Fixed Timestep", "0.01667 s (60 Hz)"));
    };
    let tc = ctx.toolchain;
    let rustc_color = if ctx.rustc_probe.valid {
        theme.accent
    } else {
        theme.muted
    };
    let slangc_color = if ctx.slangc_probe.valid {
        theme.accent
    } else {
        theme.muted
    };
    let ide_color = if ctx.ide_probe.valid {
        theme.accent
    } else {
        theme.muted
    };

    root = root
        .child(text(
            theme.text_strong,
            theme.font_size_small,
            "External Tools (Project Compilation Only)",
        ))
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(
                    text(theme.text_soft, theme.font_size_small, "rustc").width(Length::Px(60.0)),
                )
                .child(
                    text_field(
                        "settings:rustc_path",
                        &tc.rustc_path,
                        "Auto (PATH) or /path/to/rustc",
                    )
                    .grow(1.0),
                )
                .child(button("settings:rustc_reset", "PATH")),
        )
        .child(text(
            rustc_color,
            theme.font_size_small,
            ctx.rustc_probe.summary(),
        ))
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(
                    text(theme.text_soft, theme.font_size_small, "slangc").width(Length::Px(60.0)),
                )
                .child(
                    text_field(
                        "settings:slangc_path",
                        &tc.slangc_path,
                        "Auto (PATH) or /path/to/slangc",
                    )
                    .grow(1.0),
                )
                .child(button("settings:slangc_reset", "PATH")),
        )
        .child(text(
            slangc_color,
            theme.font_size_small,
            ctx.slangc_probe.summary(),
        ))
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(text(theme.text_soft, theme.font_size_small, "IDE").width(Length::Px(60.0)))
                .child(button("settings:ide_kind", tc.ide_kind.display_name()))
                .child(
                    text_field(
                        "settings:ide_path",
                        &tc.ide_path,
                        "Optional IDE executable path",
                    )
                    .grow(1.0),
                ),
        )
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .align(Align::Center)
                .child(
                    text(theme.text_soft, theme.font_size_small, "IDE Args")
                        .width(Length::Px(60.0)),
                )
                .child(
                    text_field(
                        "settings:ide_args",
                        &tc.ide_args,
                        "{project} -g {file}:{line}",
                    )
                    .grow(1.0),
                )
                .child(button("settings:probe", "Detect")),
        )
        .child(text(
            ide_color,
            theme.font_size_small,
            ctx.ide_probe.summary(),
        ))
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .child(toggle_button(
                    "settings:hr_code",
                    "Hot Reload Code",
                    tc.hot_reload_code,
                ))
                .child(toggle_button(
                    "settings:hr_assets",
                    "Hot Reload Assets",
                    tc.hot_reload_assets,
                ))
                .child(toggle_button(
                    "settings:hr_shaders",
                    "Hot Reload Shaders",
                    tc.hot_reload_shaders,
                )),
        );

    if let Some(status) = ctx.status_message {
        root = root.child(text(theme.text, theme.font_size_small, status));
    }
    root
}

fn build_build_settings(
    theme: &Theme,
    i18n: &EditorI18n,
    settings_ctx: Option<&ProjectSettingsCtx<'_>>,
) -> ElementBox {
    let project_root = settings_ctx
        .map(|c| c.toolchain.project_root.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".".to_string());
    let mut panel = panel_shell(theme, i18n.t("window.build_settings"))
        .child(info_row(theme, "Project Root", &project_root))
        .child(info_row(
            theme,
            "Entry Scene",
            "assets/scenes/default.scene.json",
        ))
        .child(
            row()
                .width(Length::Percent(100.0))
                .gap(6.0)
                .child(button("build:run", "Build Standalone Binary"))
                .child(button("build:reload_code", "Reload Code"))
                .child(button("build:reload_assets", "Reload Assets"))
                .child(button("build:reload_shaders", "Reload Shaders")),
        );
    if let Some(status) = settings_ctx.and_then(|c| c.status_message) {
        panel = panel.child(text(theme.text, theme.font_size_small, status));
    }
    panel
}
