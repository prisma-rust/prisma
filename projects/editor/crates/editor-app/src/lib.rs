//! Prisma self-hosted editor ("editor as a game") entry & modular workspace.

#![deny(warnings)]

pub mod about;
pub mod bridge;
pub mod commands;
pub mod i18n;
pub mod inspector;
pub mod menus;
pub mod panels;
pub mod project;
pub mod state;
pub mod widgets;

use std::path::PathBuf;

use glam::Vec2;
use prism_app::Subsystem;
use prism_runtime_host::{ProjectModule, ProjectSession};
use prism_ui::prelude::*;

use crate::about::{about_default_rect, build_about_body_localized, ABOUT_CLOSE_KEY};
use crate::commands::{EditorCommand, LayoutPreset, ReversibleCommand, UndoStack};
use crate::i18n::EditorI18n;
use crate::menus::{build_menus, menu_actions_to_commands};
use crate::panels::frame_debugger::FrameDebuggerState;
use crate::panels::profiler::{EditorFrameTimings, MemorySnapshot, ProfilerState, ProfilerTab};
use crate::panels::windows::{self, ProjectSettingsCtx, ToolWindowCtx};
use crate::panels::{EditorPanel, EditorPlugin, PanelRegistry, PanelViewCtx};
use crate::project::hot_reload::ProjectHotReloader;
use crate::project::project_build::{build_project_binary, SdkLayout};
use crate::project::toolchain::{ExternalToolsConfig, ToolProbe, ToolSource};
use crate::state::{EditorDocument, EditorSession};
use crate::widgets::{
    editor_status_bar, editor_toolbar, toolbar_action_to_command, StatusBarInfo, ToolbarTelemetry,
};

pub use crate::state::{EditorEntity, GizmoMode};

/// Retained editor coordinator hosted as a resource inside `prism-app` / `prism-engine`.
pub struct EditorUiState {
    pub doc: EditorDocument,
    pub session: EditorSession,
    pub undo: UndoStack,
    pub panels: PanelRegistry,
    pub tree: UiTree,
    pub draw_list: UiDrawList,
    /// Design tokens every widget reads; switching it restyles the whole editor.
    pub theme: Theme,
    /// Which menu is open. Editor policy, so it lives here rather than in the UI kernel.
    pub menu: MenuState,
    /// Whether the About dialog is on screen.
    pub about_open: bool,
    /// Unity-style docking tree and floating container windows.
    pub window_layout: WindowLayout,
    /// Uploaded Lucide SVG icon bindless textures.
    pub icons: IconSet,
    /// Config-driven JSON localization (`locales/*.json`).
    pub i18n: EditorI18n,
    /// Last known viewport size for centring newly opened floating windows.
    last_viewport: Vec2,
    /// Cursor the UI wants this frame, forwarded to the platform layer.
    pub desired_cursor: CursorHint,
    /// Set when the user asks to quit; the host app leaves the event loop.
    pub exit_requested: bool,
    /// Input signature of the last processed frame, used to skip idle rebuilds.
    last_frame_sig: Option<u64>,
    /// Whether any UI animation is still running.
    has_active_animations: bool,
    /// Per-project External Tools configuration (`rustc`, `slangc`, IDE).
    pub toolchain: ExternalToolsConfig,
    /// Cached probe result for the configured `rustc`.
    pub rustc_probe: ToolProbe,
    /// Cached probe result for the configured `slangc`.
    pub slangc_probe: ToolProbe,
    /// Cached probe result for the configured external IDE.
    pub ide_probe: ToolProbe,
    /// Discovered precompiled Engine SDK (for source-free project builds).
    pub sdk: Option<SdkLayout>,
    /// File watcher for project code, assets, and shaders.
    hot_reloader: ProjectHotReloader,
    /// Path of the most recently hot-reloaded project cdylib.
    pub loaded_module_path: Option<PathBuf>,
    /// Last build / hot-reload / IDE launch status message.
    pub status_message: Option<String>,
    /// Engine-level project simulation pause state (distinct from `time_scale = 0`).
    pub simulation_paused: bool,
    /// Pending single-frame simulation steps requested while paused.
    pub step_frames_pending: u32,
    /// Live Profiler and DeepTrace state.
    pub profiler: ProfilerState,
    /// Live Frame Debugger state.
    pub frame_debugger: FrameDebuggerState,
    /// Self-profiling timings of the most recent `build_and_step` execution.
    last_build_timings: EditorFrameTimings,
    /// Cached scaled overlay packet to avoid re-translating `draw_list` on idle frames.
    cached_overlay: Option<(f32, prism_ui_draw::UiOverlayInput)>,
    /// Elapsed session timestamp of the last hot-reload directory poll.
    last_hot_reload_poll_sec: f64,
}

std::thread_local! {
    static HOT_PROJECT_SESSION: std::cell::RefCell<Option<ProjectSession>> =
        const { std::cell::RefCell::new(None) };
}

fn unprobed_default(label: &str) -> ToolProbe {
    ToolProbe {
        executable: None,
        source: ToolSource::SystemPath,
        version: None,
        valid: false,
        error: Some(format!("{label} (click Detect to probe)")),
    }
}

impl Default for EditorUiState {
    fn default() -> Self {
        let panels = PanelRegistry::default();
        let i18n = EditorI18n::default();
        let window_layout = windows::build_layout(
            LayoutPreset::Default,
            &panels,
            &i18n,
            ABOUT_CLOSE_KEY.into_node_key(),
        );
        let toolchain = ExternalToolsConfig::default();
        Self {
            doc: EditorDocument::default(),
            session: EditorSession::default(),
            undo: UndoStack::default(),
            panels,
            tree: UiTree::new(),
            draw_list: UiDrawList::default(),
            theme: Theme::dark(),
            menu: MenuState::default(),
            about_open: false,
            window_layout,
            icons: IconSet::default(),
            i18n,
            last_viewport: Vec2::new(1280.0, 720.0),
            desired_cursor: CursorHint::Default,
            exit_requested: false,
            last_frame_sig: None,
            has_active_animations: false,
            toolchain,
            rustc_probe: unprobed_default("rustc"),
            slangc_probe: unprobed_default("slangc"),
            ide_probe: unprobed_default("IDE"),
            sdk: None,
            hot_reloader: ProjectHotReloader::default(),
            loaded_module_path: None,
            status_message: None,
            simulation_paused: false,
            step_frames_pending: 0,
            profiler: ProfilerState::default(),
            frame_debugger: FrameDebuggerState::default(),
            last_build_timings: EditorFrameTimings::default(),
            cached_overlay: None,
            last_hot_reload_poll_sec: 0.0,
        }
    }
}

impl EditorUiState {
    fn view_ctx(&self, viewport_size: Vec2) -> PanelViewCtx<'_> {
        PanelViewCtx {
            doc: &self.doc,
            session: &self.session,
            theme: &self.theme,
            i18n: &self.i18n,
            icons: &self.icons,
            viewport_size,
        }
    }

    /// Register a plugin and refresh window metadata/layout.
    pub fn register_plugin(&mut self, plugin: &dyn EditorPlugin) {
        self.panels.install_plugin(plugin);
        self.panels
            .register_windows(&mut self.window_layout, &self.i18n);
    }

    /// Register a standalone panel and refresh window metadata.
    pub fn register_panel(&mut self, panel: Box<dyn EditorPanel>) {
        self.panels.register(panel);
        self.panels
            .register_windows(&mut self.window_layout, &self.i18n);
    }

    /// Build the editor's top-level menu bar definition.
    pub fn menus(&self) -> Vec<Menu> {
        let ctx = self.view_ctx(self.last_viewport);
        build_menus(&ctx, &self.panels, &self.window_layout, &self.undo)
    }

    /// Apply menu commands triggered this frame by translating them to [`EditorCommand`]s.
    pub fn apply_menu_actions(&mut self, actions: Vec<MenuAction>) {
        let cmds = menu_actions_to_commands(actions);
        self.apply_commands(cmds);
    }

    /// Central command dispatcher: the single mutator of editor state.
    pub fn apply_commands(&mut self, cmds: Vec<EditorCommand>) {
        for cmd in cmds {
            match cmd {
                EditorCommand::Doc(doc_cmd) => {
                    doc_cmd.apply(&mut self.doc);
                    self.undo.push(doc_cmd);
                }
                EditorCommand::PreviewField {
                    entity_id,
                    component,
                    field,
                    axis,
                    value,
                } => {
                    self.doc
                        .apply_field_value(entity_id, &component, &field, axis, value);
                }
                EditorCommand::Undo => {
                    if let Some(doc_cmd) = self.undo.pop_undo() {
                        doc_cmd.revert(&mut self.doc);
                    }
                }
                EditorCommand::Redo => {
                    if let Some(doc_cmd) = self.undo.pop_redo() {
                        doc_cmd.apply(&mut self.doc);
                    }
                }
                EditorCommand::SelectEntity(id) => self.doc.selected_entity = id,
                EditorCommand::SetEntityExpanded { id, expanded } => {
                    if expanded {
                        self.doc.expanded.insert(id);
                    } else {
                        self.doc.expanded.remove(&id);
                    }
                }
                EditorCommand::SetSearchQuery(query) => self.session.search_query = query,
                EditorCommand::SetAssetSearchQuery(query) => {
                    self.session.asset_search_query = query;
                }
                EditorCommand::ConsoleClear => self.session.console_logs.clear(),
                EditorCommand::ConsoleToggleInfo => {
                    self.session.console_show_info = !self.session.console_show_info;
                }
                EditorCommand::ConsoleToggleWarn => {
                    self.session.console_show_warn = !self.session.console_show_warn;
                }
                EditorCommand::ConsoleToggleError => {
                    self.session.console_show_error = !self.session.console_show_error;
                }
                EditorCommand::SetGizmoMode(mode) => self.session.gizmo_mode = mode,
                EditorCommand::SetPlaying(playing) => self.session.playing = playing,
                EditorCommand::TogglePlay => self.session.playing = !self.session.playing,
                EditorCommand::ToggleGrid => self.session.show_grid = !self.session.show_grid,
                EditorCommand::ToggleGizmos => {
                    self.session.show_gizmos = !self.session.show_gizmos;
                }
                EditorCommand::SetTheme(preset) => self.theme = Theme::from_preset(preset),
                EditorCommand::SetLocale(locale) => {
                    self.i18n.locale = locale;
                    self.sync_all_window_titles();
                }
                EditorCommand::ToggleWindow(id) => {
                    if self.window_layout.is_window_open(&id) {
                        self.window_layout.close_window(&id);
                    } else {
                        self.window_layout.get_window(&id);
                    }
                }
                EditorCommand::OpenWindow(id) => {
                    if !self.window_layout.is_window_open(&id) {
                        self.window_layout.get_window(&id);
                    }
                }
                EditorCommand::ToggleToolbarStats => {
                    self.session.show_toolbar_stats = !self.session.show_toolbar_stats;
                }
                EditorCommand::SetUiScale(scale) => {
                    self.session.ui_scale_override = scale;
                }
                EditorCommand::OpenAbout => {
                    let rect = about_default_rect(&self.theme, self.last_viewport);
                    self.window_layout
                        .show_floating(&"about".into(), rect, true);
                    self.about_open = true;
                }
                EditorCommand::CloseAbout => {
                    self.window_layout.close_window(&"about".into());
                    self.about_open = false;
                }
                EditorCommand::ResetLayout => self.set_layout(LayoutPreset::Default),
                EditorCommand::SetLayout(preset) => self.set_layout(preset),
                EditorCommand::RequestExit => self.exit_requested = true,
                EditorCommand::SelectAll => {
                    if let Some(first) = self.doc.entities.first() {
                        self.doc.selected_entity = first.id;
                    }
                }
                EditorCommand::DuplicateSelected => {
                    if let Some(src) = self.doc.selected_entity_ref().cloned() {
                        let mut dup = src;
                        dup.id = self.doc.next_entity_id();
                        dup.name = format!("{} (Copy)", dup.name);
                        self.doc.selected_entity = dup.id;
                        self.doc.entities.push(dup);
                        self.doc.dirty = true;
                    }
                }
                EditorCommand::DeleteSelected => {
                    let id = self.doc.selected_entity;
                    if id != 1 {
                        self.doc.entities.retain(|e| e.id != id);
                        self.doc.selected_entity = self.doc.entities.first().map_or(0, |e| e.id);
                        self.doc.dirty = true;
                    }
                }
                EditorCommand::SetToolchainRustc(path) => {
                    self.toolchain.rustc_path = path;
                    self.rustc_probe = self.toolchain.probe_rustc();
                    let _ = self.toolchain.save();
                    self.sync_sdk_cargo_config();
                }
                EditorCommand::SetToolchainSlangc(path) => {
                    self.toolchain.slangc_path = path;
                    self.slangc_probe = self.toolchain.probe_slangc();
                    let _ = self.toolchain.save();
                }
                EditorCommand::CycleIdeKind => {
                    self.toolchain.ide_kind = self.toolchain.ide_kind.next();
                    self.ide_probe = self.toolchain.probe_ide();
                    let _ = self.toolchain.save();
                }
                EditorCommand::SetIdePath(path) => {
                    self.toolchain.ide_path = path;
                    self.ide_probe = self.toolchain.probe_ide();
                    let _ = self.toolchain.save();
                }
                EditorCommand::SetIdeArgs(args) => {
                    self.toolchain.ide_args = args;
                    let _ = self.toolchain.save();
                }
                EditorCommand::RefreshToolProbes => self.refresh_tool_probes(),
                EditorCommand::ToggleHotReloadCode => {
                    self.toolchain.hot_reload_code = !self.toolchain.hot_reload_code;
                    let _ = self.toolchain.save();
                }
                EditorCommand::ToggleHotReloadAssets => {
                    self.toolchain.hot_reload_assets = !self.toolchain.hot_reload_assets;
                    let _ = self.toolchain.save();
                }
                EditorCommand::ToggleHotReloadShaders => {
                    self.toolchain.hot_reload_shaders = !self.toolchain.hot_reload_shaders;
                    let _ = self.toolchain.save();
                }
                EditorCommand::OpenInIde { path, line } => {
                    let p = PathBuf::from(&path);
                    match self.toolchain.launch_ide(&p, line) {
                        Ok(()) => {
                            self.status_message = Some(format!("Opened {path} in IDE"));
                        }
                        Err(err) => {
                            self.status_message = Some(err);
                        }
                    }
                }
                EditorCommand::BuildProjectBinary => {
                    self.refresh_tool_probes();
                    self.sync_sdk_cargo_config();
                    match build_project_binary(
                        &self.toolchain,
                        &self.rustc_probe,
                        &self.slangc_probe,
                        self.sdk.as_ref(),
                    ) {
                        Ok(msg) => self.status_message = Some(msg),
                        Err(err) => self.status_message = Some(format!("Build failed: {err}")),
                    }
                }
                EditorCommand::HotReloadCode => self.perform_code_hot_reload(),
                EditorCommand::HotReloadAssets => self.perform_asset_hot_reload(),
                EditorCommand::HotReloadShaders => self.perform_shader_hot_reload(&[]),
                EditorCommand::ToggleProjectPause => {
                    self.simulation_paused = !self.simulation_paused;
                }
                EditorCommand::StepProjectFrame => {
                    self.simulation_paused = true;
                    self.step_frames_pending = self.step_frames_pending.saturating_add(1);
                }
                EditorCommand::SetProfilerTab(tab) => self.profiler.tab = tab,
                EditorCommand::ToggleProfilerLive => {
                    self.profiler.live = !self.profiler.live;
                    if self.profiler.live {
                        self.profiler.selected_frame = None;
                    }
                }
                EditorCommand::SelectProfilerHistoryFrame(idx) => {
                    self.profiler.select_history_frame(idx);
                }
                EditorCommand::StepProfilerHistoryFrame(delta) => {
                    self.profiler.step_history_frame(delta);
                }
                EditorCommand::ClearEditorHitches => {
                    self.profiler.clear_editor_hitches();
                }
                EditorCommand::ToggleDeepTrace => {
                    self.profiler.deeptrace_enabled = !self.profiler.deeptrace_enabled;
                    prism_engine::util::timing::set_live_trace_enabled(
                        self.profiler.deeptrace_enabled,
                    );
                }
                EditorCommand::ClearDeepTrace => {
                    prism_engine::util::timing::clear_live_spans();
                    self.profiler.clear_trace();
                }
                EditorCommand::SetDeepTraceFilter(filter) => {
                    self.profiler.deeptrace_filter = filter;
                }
                EditorCommand::SelectDeepTraceFrame(frame) => {
                    self.profiler.deeptrace_selected_frame = frame;
                }
                EditorCommand::ExportDeepTrace => {
                    let out_path = self
                        .toolchain
                        .project_root
                        .join("target/diag/deeptrace.json");
                    match self.profiler.export_chrome_trace(&out_path) {
                        Ok(count) => {
                            self.profiler.export_status =
                                Some(format!("Exported {count} spans to {}", out_path.display()));
                        }
                        Err(err) => {
                            self.profiler.export_status = Some(format!("Export failed: {err}"));
                        }
                    }
                }
                EditorCommand::CaptureFrameDebugger => {
                    self.simulation_paused = true;
                    self.frame_debugger.capture_requested = true;
                }
                EditorCommand::SetFrameDebuggerTab(tab) => self.frame_debugger.tab = tab,
                EditorCommand::SelectDebuggerPass(idx) => {
                    self.frame_debugger.selected_pass = idx;
                }
                EditorCommand::SelectDebuggerDrawCall(idx) => {
                    self.frame_debugger.selected_draw_call = idx;
                }
                EditorCommand::StepDebuggerDrawCall(delta) => {
                    self.frame_debugger.step_draw_call(delta);
                }
                EditorCommand::ToggleDebuggerDrawRange => {
                    self.frame_debugger.draw_range_enabled =
                        !self.frame_debugger.draw_range_enabled;
                    self.frame_debugger.sync_draw_range();
                }
                EditorCommand::ToggleDebuggerPassBypass(name) => {
                    self.frame_debugger.toggle_bypass_pass(&name);
                }
                EditorCommand::SetDebuggerMaterialOverride(mode) => {
                    self.frame_debugger.set_material_override(mode);
                }
                EditorCommand::ToggleDebuggerFreezeTemporal => {
                    self.frame_debugger.toggle_freeze_temporal();
                }
                EditorCommand::ToggleDebuggerPessimisticBarrier => {
                    self.frame_debugger.toggle_pessimistic_barrier();
                }
                EditorCommand::ResetDebuggerOverrides => {
                    self.frame_debugger.reset_debug_control();
                }
                EditorCommand::TriggerPassDump => {
                    let dir = self.toolchain.project_root.join("target/diag/passes");
                    let target_frame = self.profiler.latest_stats.render_seq.saturating_add(1);
                    self.frame_debugger.pending_pass_dump = Some((dir.clone(), target_frame));
                    self.frame_debugger.status_message = Some(format!(
                        "Pass dump queued for frame {target_frame} -> {}",
                        dir.display()
                    ));
                }
            }
        }
    }

    /// Re-probe `rustc`, `slangc`, and the configured IDE, and discover any Engine SDK.
    pub fn refresh_tool_probes(&mut self) {
        self.rustc_probe = self.toolchain.probe_rustc();
        self.slangc_probe = self.toolchain.probe_slangc();
        self.ide_probe = self.toolchain.probe_ide();
        if self.sdk.is_none() {
            self.sdk = SdkLayout::discover();
        }
    }

    fn sync_sdk_cargo_config(&self) {
        if let Some(sdk) = &self.sdk {
            let _ = sdk.sync_project_cargo_config(&self.toolchain.project_root, &self.rustc_probe);
        }
    }

    fn perform_code_hot_reload(&mut self) {
        if !self.rustc_probe.valid {
            self.rustc_probe = self.toolchain.probe_rustc();
        }
        match ProjectHotReloader::reload_code(
            &self.toolchain,
            &self.rustc_probe,
            &self.slangc_probe,
            self.sdk.as_ref(),
        ) {
            Ok(cdylib) => match ProjectModule::load_copy(&cdylib).and_then(ProjectModule::start) {
                Ok(session) => {
                    HOT_PROJECT_SESSION.with(|slot| {
                        *slot.borrow_mut() = Some(session);
                    });
                    self.loaded_module_path = Some(cdylib.clone());
                    self.status_message = Some(format!("Hot reloaded code: {}", cdylib.display()));
                }
                Err(err) => {
                    self.status_message = Some(format!("Module load error: {err}"));
                }
            },
            Err(err) => {
                self.status_message = Some(format!("Code reload failed: {err}"));
            }
        }
    }

    fn perform_asset_hot_reload(&mut self) {
        let scanned = ProjectHotReloader::scan_project_assets(&self.toolchain.project_root);
        if !scanned.is_empty() {
            self.doc.assets = scanned;
        }
        self.status_message = Some(format!(
            "Assets refreshed ({} files)",
            self.doc.assets.len()
        ));
    }

    fn perform_shader_hot_reload(&mut self, changed: &[PathBuf]) {
        if !self.slangc_probe.valid {
            self.slangc_probe = self.toolchain.probe_slangc();
        }
        match ProjectHotReloader::reload_shaders(
            &self.slangc_probe,
            &self.toolchain.project_root,
            changed,
        ) {
            Ok(compiled) => {
                self.status_message = Some(format!("Compiled {} shader(s)", compiled.len()));
            }
            Err(err) => {
                self.status_message = Some(format!("Shader reload failed: {err}"));
            }
        }
    }

    /// Poll project directories and trigger hot reload for changed code, assets, or shaders.
    pub fn poll_hot_reload(&mut self) {
        let batch = self.hot_reloader.poll_changes(&self.toolchain);
        if !batch.shaders_changed.is_empty() {
            self.perform_shader_hot_reload(&batch.shaders_changed);
        }
        if !batch.assets_changed.is_empty() {
            self.perform_asset_hot_reload();
        }
        if !batch.code_changed.is_empty() {
            self.perform_code_hot_reload();
        }
    }

    fn set_layout(&mut self, preset: LayoutPreset) {
        let icons = self.window_layout.icons.clone();
        self.window_layout = windows::build_layout(
            preset,
            &self.panels,
            &self.i18n,
            ABOUT_CLOSE_KEY.into_node_key(),
        );
        self.window_layout.icons = icons;
        self.sync_all_window_titles();
    }

    fn sync_all_window_titles(&mut self) {
        self.panels
            .sync_window_titles(&mut self.window_layout, &self.i18n);
        windows::sync_tool_window_titles(&mut self.window_layout, &self.i18n);
        if let Some(meta) = self.window_layout.windows.get_mut(&WindowId::from("about")) {
            meta.title = self.i18n.t("window.about").to_string();
        }
    }

    /// Build one frame of the self-hosted editor UI and process interaction actions.
    pub fn build_and_step(
        &mut self,
        viewport_size: Vec2,
        input: &UiInput,
        dt: f32,
    ) -> Vec<UiAction> {
        let build_start = std::time::Instant::now();
        self.last_viewport = viewport_size;
        self.tree.begin_frame();

        let theme = self.theme;
        let menu_state = self.menu.clone();
        let menus = self.menus();
        let workspace_top = theme.menu_bar_height + 37.0;
        let status_bar_height = 25.0;
        let workspace = Rect::new(
            0.0,
            workspace_top,
            viewport_size.x,
            (viewport_size.y - workspace_top - status_bar_height).max(0.0),
        );

        {
            let view_ctx = PanelViewCtx {
                doc: &self.doc,
                session: &self.session,
                theme: &theme,
                i18n: &self.i18n,
                icons: &self.icons,
                viewport_size,
            };
            let toolbar = editor_toolbar(
                &self.icons,
                &theme,
                self.session.gizmo_mode,
                self.session.playing,
                self.undo.can_undo(),
                self.undo.can_redo(),
                ToolbarTelemetry {
                    show: self.session.show_toolbar_stats,
                    fps: self.profiler.latest_stats.fps,
                    cpu_ms: self.profiler.latest_stats.frame_time_ms,
                    gpu_ms: self
                        .profiler
                        .latest_stats
                        .gpu_timings
                        .as_ref()
                        .filter(|g| g.supported)
                        .map(|g| g.frame_or_total_ms()),
                    editor_ui_ms: self.profiler.latest_editor.tick_ms,
                    simulation_paused: self.simulation_paused,
                    show_grid: self.session.show_grid,
                    show_gizmos: self.session.show_gizmos,
                },
            );
            let status_bar = editor_status_bar(
                &theme,
                &StatusBarInfo {
                    status_message: self.status_message.as_deref(),
                    entity_count: self.doc.entities.len(),
                    selected_name: self.doc.selected_entity_ref().map(|e| e.name.as_str()),
                    selected_id: self.doc.selected_entity,
                    dirty: self.doc.dirty,
                    ui_scale: self.session.ui_scale_override.unwrap_or(1.0),
                    ui_scale_auto: self.session.ui_scale_override.is_none(),
                },
            );
            let mut ui = UiContext::new(&mut self.tree);
            let root = ui.mount(
                col()
                    .size(Length::Px(viewport_size.x), Length::Px(viewport_size.y))
                    .bg(theme.bg),
            );
            ui.with_parent(root, |ui| {
                MenuBar::new(theme, viewport_size)
                    .icons(self.icons.clone())
                    .menus(menus)
                    .mount(ui, &menu_state);
            });
            let overlay = ui.tree.overlay_root(viewport_size);
            ui.with_parent(root, |ui| {
                ui.mount(
                    col()
                        .width(Length::Percent(100.0))
                        .grow(1.0)
                        .child(toolbar)
                        .child(divider(false))
                        .child(spacer())
                        .child(divider(false))
                        .child(status_bar),
                );
                let i18n = &self.i18n;
                let settings_ctx = ProjectSettingsCtx {
                    toolchain: &self.toolchain,
                    rustc_probe: &self.rustc_probe,
                    slangc_probe: &self.slangc_probe,
                    ide_probe: &self.ide_probe,
                    status_message: self.status_message.as_deref(),
                };
                let tool_ctx = ToolWindowCtx {
                    settings: Some(&settings_ctx),
                    session: &self.session,
                    profiler: &self.profiler,
                    frame_debugger: &self.frame_debugger,
                    simulation_paused: self.simulation_paused,
                };
                self.window_layout
                    .mount(ui, overlay, &theme, workspace, &mut |win_id, ui| {
                        if win_id.as_str() == "about" {
                            ui.mount(build_about_body_localized(&theme, i18n));
                        } else if !self.panels.mount_panel(win_id.as_str(), &view_ctx, ui) {
                            if let Some(body) =
                                windows::build_tool_window(win_id.as_str(), &theme, i18n, &tool_ctx)
                            {
                                ui.mount(body);
                            }
                        }
                    });
            });
            mount_active_tooltip(&mut ui, &theme, viewport_size);
        }

        let ui_build_ms = build_start.elapsed().as_secs_f32() * 1000.0;
        let layout_start = std::time::Instant::now();
        {
            let _layout = prism_engine::util::timing::span("editor::ui_layout");
            self.tree.compute_layout(viewport_size);
        }
        self.window_layout.sync_tab_rects(&self.tree);
        let ui_layout_ms = layout_start.elapsed().as_secs_f32() * 1000.0;
        let input_start = std::time::Instant::now();
        let actions = {
            let _input = prism_engine::util::timing::span("editor::ui_input");
            self.tree.process_input(input)
        };
        if self.menu.open().is_none() {
            self.window_layout.step_input(workspace, input, &actions);
        }
        self.about_open = self.window_layout.is_window_open(&"about".into());
        self.desired_cursor =
            if self.menu.open().is_some() || self.window_layout.has_open_context_menu() {
                self.tree.desired_cursor()
            } else {
                let dock_cursor = self.window_layout.desired_cursor(input.pointer_pos);
                if dock_cursor != CursorHint::Default {
                    dock_cursor
                } else {
                    self.tree.desired_cursor()
                }
            };

        {
            let definitions = self.menus();
            self.menu.sync_hover_timed(&self.tree, dt, |id| {
                definitions
                    .iter()
                    .find(|menu| menu.id == id)
                    .map(|menu| menu.entries.clone())
            });
        }

        let mut menu_actions = self.menu.handle_actions(&actions);
        {
            let definitions = self.menus();
            if self.menu.open().is_some() {
                menu_actions.extend(self.menu.step_keyboard(input, &definitions));
            } else if !self.tree.is_text_input_focused() || input.ctrl_held || input.alt_held {
                if let Some(action) = MenuState::match_shortcut(&definitions, input) {
                    menu_actions.push(action);
                }
            }
        }
        let mut cmds = menu_actions_to_commands(menu_actions);
        if self.menu.open().is_none()
            && !self.tree.is_text_input_focused()
            && !input.ctrl_held
            && !input.alt_held
        {
            for key in &input.pressed_keys {
                match key {
                    UiKey::Char('w') => {
                        cmds.push(EditorCommand::SetGizmoMode(GizmoMode::Translate))
                    }
                    UiKey::Char('e') => cmds.push(EditorCommand::SetGizmoMode(GizmoMode::Rotate)),
                    UiKey::Char('r') => cmds.push(EditorCommand::SetGizmoMode(GizmoMode::Scale)),
                    UiKey::Char('g') => cmds.push(EditorCommand::ToggleGrid),
                    UiKey::Delete => cmds.push(EditorCommand::DeleteSelected),
                    UiKey::Escape if self.about_open => cmds.push(EditorCommand::CloseAbout),
                    _ => {}
                }
            }
        }
        {
            let view_ctx = PanelViewCtx {
                doc: &self.doc,
                session: &self.session,
                theme: &self.theme,
                i18n: &self.i18n,
                icons: &self.icons,
                viewport_size,
            };
            for action in &actions {
                if let UiAction::Clicked(key) = action {
                    if *key == ABOUT_CLOSE_KEY.into_node_key() {
                        cmds.push(EditorCommand::CloseAbout);
                        continue;
                    }
                }
                if let Some(cmd) = toolbar_action_to_command(action) {
                    cmds.push(cmd);
                    continue;
                }
                if windows::handle_tool_window_action(
                    action,
                    &self.profiler,
                    &self.frame_debugger,
                    &mut cmds,
                ) {
                    continue;
                }
                self.panels.handle_action(action, &view_ctx, &mut cmds);
            }
        }
        self.apply_commands(cmds);

        self.has_active_animations = self.tree.step_animations(dt);
        let ui_input_ms = input_start.elapsed().as_secs_f32() * 1000.0;
        let draw_start = std::time::Instant::now();
        {
            let mut draw = prism_engine::util::timing::span("editor::ui_draw_list");
            self.tree.default_text_shadow =
                Some((theme.text_shadow_offset, theme.text_shadow_color));
            self.tree.build_draw_list(&mut self.draw_list);
            draw.detail(format!("commands={}", self.draw_list.commands.len()));
        }
        let ui_draw_list_ms = draw_start.elapsed().as_secs_f32() * 1000.0;
        self.last_build_timings = EditorFrameTimings {
            tick_ms: 0.0,
            ui_build_ms,
            ui_layout_ms,
            ui_input_ms,
            ui_draw_list_ms,
            bridge_submit_ms: 0.0,
            ui_nodes: self.tree.node_count(),
            draw_commands: self.draw_list.commands.len(),
            open_windows: self
                .window_layout
                .windows
                .keys()
                .filter(|id| self.window_layout.is_window_open(id))
                .count(),
            idle_skipped: false,
            active_animations: self.has_active_animations,
        };
        actions
    }
}

fn sync_uploaded_icons(world: &prism_engine::ecs::World, state: &mut EditorUiState) {
    let Some(uploaded) = world.get_resource::<prism_engine::ui::UploadedUiImages>() else {
        return;
    };
    let Ok(slots) = uploaded.slots.lock() else {
        return;
    };
    for kind in IconKind::ALL {
        if state.icons.get(kind).is_none() {
            if let Some(&slot) = slots.get(kind.key()) {
                let tex = UiTextureId(slot);
                state.icons.insert(kind, tex);
                state.window_layout.icons.insert(kind, tex);
            }
        }
    }
}

fn frame_input_signature(screen: Vec2, input: &UiInput, state: &EditorUiState) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    screen.x.to_bits().hash(&mut h);
    screen.y.to_bits().hash(&mut h);
    input.pointer_pos.x.to_bits().hash(&mut h);
    input.pointer_pos.y.to_bits().hash(&mut h);
    input.primary_down.hash(&mut h);
    input.primary_just_pressed.hash(&mut h);
    input.primary_just_released.hash(&mut h);
    input.secondary_just_pressed.hash(&mut h);
    input.scroll_delta.x.to_bits().hash(&mut h);
    input.scroll_delta.y.to_bits().hash(&mut h);
    input.shift_held.hash(&mut h);
    input.ctrl_held.hash(&mut h);
    input.text_committed.hash(&mut h);
    input.backspace_pressed.hash(&mut h);
    input.escape_pressed.hash(&mut h);
    state.session.playing.hash(&mut h);
    state.session.show_toolbar_stats.hash(&mut h);
    state.simulation_paused.hash(&mut h);
    state.icons.get(IconKind::Menu).is_some().hash(&mut h);
    if state.window_layout.is_window_open(&"profiler".into())
        || state.window_layout.is_window_open(&"debug_stats".into())
    {
        (state.profiler.latest_stats.render_seq / 6).hash(&mut h);
        state.profiler.selected_frame.hash(&mut h);
        (state.profiler.tab as u8).hash(&mut h);
        (state.profiler.deeptrace_spans.len() / 16).hash(&mut h);
    } else if state.session.show_toolbar_stats {
        (state.profiler.latest_stats.render_seq / 15).hash(&mut h);
    }
    if state.window_layout.is_window_open(&"frame_debugger".into()) {
        state
            .frame_debugger
            .report
            .as_ref()
            .map(|r| r.frame)
            .hash(&mut h);
    }
    h.finish()
}

fn editor_system(world: &mut prism_engine::ecs::World, dt: f32) {
    let tick_start = std::time::Instant::now();
    let _span = prism_engine::util::timing::span("editor::tick");
    let mut state = world.remove_resource::<EditorUiState>().unwrap_or_default();
    sync_uploaded_icons(world, &mut state);
    state.session.elapsed_time += dt as f64;
    if (state.toolchain.hot_reload_code
        || state.toolchain.hot_reload_assets
        || state.toolchain.hot_reload_shaders)
        && state.session.elapsed_time - state.last_hot_reload_poll_sec >= 1.0
    {
        state.last_hot_reload_poll_sec = state.session.elapsed_time;
        state.poll_hot_reload();
    }
    let ui_scale = bridge::resolve_ui_scale(world, state.session.ui_scale_override);
    let screen = bridge::screen_size_scaled(world, ui_scale);
    let input = bridge::read_engine_input_scaled(world, state.session.elapsed_time, ui_scale);
    let sig = frame_input_signature(screen, &input, &state);
    let can_skip = state.last_frame_sig == Some(sig)
        && !state.has_active_animations
        && !state.menu.any_open()
        && !state.draw_list.commands.is_empty();
    if !can_skip {
        state.build_and_step(screen, &input, dt);
        state.last_frame_sig = Some(sig);
        state.cached_overlay = None;
    }
    let submit_start = std::time::Instant::now();
    let needs_overlay_rebuild = state
        .cached_overlay
        .as_ref()
        .is_none_or(|(cached_scale, _)| (*cached_scale - ui_scale).abs() > 1e-4);
    if needs_overlay_rebuild {
        let packet = bridge::to_ui_overlay_scaled(&state.draw_list, ui_scale);
        state.cached_overlay = Some((ui_scale, packet));
    }
    if let Some((_, ref packet)) = state.cached_overlay {
        bridge::submit_overlay_packet(world, packet);
    }
    let bridge_submit_ms = submit_start.elapsed().as_secs_f32() * 1000.0;
    bridge::submit_cursor(world, state.desired_cursor);
    world.insert_resource(prism_engine::ui::HostUiActive(
        state.session.playing || state.has_active_animations || !can_skip,
    ));

    let tick_ms = tick_start.elapsed().as_secs_f32() * 1000.0;
    let frame_timings = if can_skip {
        EditorFrameTimings {
            tick_ms,
            bridge_submit_ms,
            ui_nodes: state.tree.node_count(),
            draw_commands: state.draw_list.commands.len(),
            open_windows: state
                .window_layout
                .windows
                .keys()
                .filter(|id| state.window_layout.is_window_open(id))
                .count(),
            idle_skipped: true,
            active_animations: state.has_active_animations,
            ..Default::default()
        }
    } else {
        EditorFrameTimings {
            tick_ms,
            bridge_submit_ms,
            ..state.last_build_timings
        }
    };
    state.profiler.record_editor_frame(frame_timings);
    let mem = MemorySnapshot {
        process_rss_bytes: None,
        entities: state.doc.entities.len(),
        assets: state.doc.assets.len(),
        undo_depth: if state.undo.can_undo() { 1 } else { 0 },
        redo_depth: if state.undo.can_redo() { 1 } else { 0 },
        ui_nodes: state.tree.node_count(),
        draw_commands: state.draw_list.commands.len(),
        deeptrace_spans: state.profiler.deeptrace_spans.len(),
    };
    state.profiler.record_memory(mem);

    if state.exit_requested {
        bridge::request_exit(world);
    }
    world.insert_resource(state);
}

fn sync_frame_debugger(debugger: &mut FrameDebuggerState, shared: &prism_app::RenderShared) {
    if debugger.capture_requested {
        shared.request_graph_report();
        debugger.capture_requested = false;
    }
    if let Some(report) = shared.read_graph_report() {
        let is_newer = debugger
            .report
            .as_ref()
            .is_none_or(|prev| report.frame != prev.frame);
        if is_newer {
            let count = report.draw_calls.len();
            debugger.report = Some(report);
            if !debugger.draw_range_enabled {
                debugger.draw_range_end = count;
            }
        }
    }
    if debugger.dirty_debug_control {
        shared.set_render_debug_control(debugger.debug_control.clone());
        debugger.dirty_debug_control = false;
    }
    if let Some((dir, target_frame)) = debugger.pending_pass_dump.take() {
        shared.request_pass_dump(dir, target_frame, None);
    }
}

struct EditorFrameHook;

impl prism_app::FrameHook for EditorFrameHook {
    fn on_tick(
        &mut self,
        _window: &prism_app::PlatformWindow,
        world: &mut prism_engine::ecs::World,
        _settings: &mut prism_app::RenderSettings,
        stats: &prism_app::RenderStats,
        shared: &prism_app::RenderShared,
    ) {
        let mut paused = false;
        let mut step_pending = 0;
        if let Some(state) = world.get_resource_mut::<EditorUiState>() {
            state.profiler.push_stats(stats);
            if state.profiler.deeptrace_enabled {
                let spans = prism_engine::util::timing::drain_live_spans();
                state.profiler.push_trace_spans(spans);
            }
            if state.window_layout.is_window_open(&"profiler".into())
                && matches!(
                    state.profiler.tab,
                    ProfilerTab::Graphic | ProfilerTab::Memory
                )
                && stats.render_seq.is_multiple_of(30)
            {
                shared.request_graph_report();
            }
            sync_frame_debugger(&mut state.frame_debugger, shared);
            paused = state.simulation_paused;
            step_pending = std::mem::take(&mut state.step_frames_pending);
        }
        let mut sim = world
            .get_resource::<prism_app::SimulationControl>()
            .copied()
            .unwrap_or_default();
        sim.paused = paused;
        sim.step_frames = sim.step_frames.saturating_add(step_pending);
        world.insert_resource(sim);
    }
}

/// Build the editor application.
///
/// Uses [`prism_app::App::hosted`] rather than [`prism_app::app`]: the editor owns
/// its own documents and loads them through [`prism_app::App::load_scene_json_file`].
pub fn build_app() -> prism_app::App {
    let _span = prism_engine::util::timing::span("editor::build_app");
    let mut app = prism_app::App::hosted(prism_app::load_config())
        .with_pointer_lock_policy(prism_app::PointerLockPolicy::Manual)
        .with_idle_throttling(true)
        .with_subsystem(Subsystem::Render)
        .with_frame_hook(EditorFrameHook);
    {
        let _state = prism_engine::util::timing::span("editor::state_default");
        let world = app.engine_mut().world_mut();
        let mut editor_state = EditorUiState::default();
        editor_state.toolchain =
            ExternalToolsConfig::load_or_default(editor_state.toolchain.project_root.clone());
        editor_state.refresh_tool_probes();
        let scanned = ProjectHotReloader::scan_project_assets(&editor_state.toolchain.project_root);
        if !scanned.is_empty() {
            editor_state.doc.assets = scanned;
        }
        world.insert_resource(editor_state);

        let mut uploads = prism_engine::ui::PendingUiImageUploads::default();
        for kind in IconKind::ALL {
            uploads.items.push(prism_engine::ui::PendingUiImageUpload {
                key: kind.key().to_string(),
                width: 48,
                height: 48,
                pixels: rasterize_lucide_svg(kind.lucide_svg(), 48),
            });
        }
        world.insert_resource(uploads);
        world.insert_resource(prism_engine::ui::UploadedUiImages::default());
    }
    app.add_host_system("editor::tick", editor_system);
    app
}

#[cfg(test)]
mod tests;
