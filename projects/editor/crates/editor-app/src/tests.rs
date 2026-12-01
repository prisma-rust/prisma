use crate::commands::DocCommand;
use crate::inspector::field_node_key;
use crate::*;

#[test]
fn schema_inspector_edit_and_undo_redo_roundtrip() {
    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);

    let key = field_node_key(
        2,
        "prism_engine::scene::LocalTransform",
        "position",
        Some(0),
    );
    let rect = editor
        .tree
        .node(editor.tree.node_by_key(key).expect("field node exists"))
        .unwrap()
        .computed_rect;
    let center = Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);

    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: center,
            primary_down: true,
            primary_just_pressed: true,
            ..Default::default()
        },
        0.016,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: center + Vec2::new(40.0, 0.0),
            primary_down: true,
            ..Default::default()
        },
        0.016,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: center + Vec2::new(40.0, 0.0),
            primary_just_released: true,
            ..Default::default()
        },
        0.016,
    );

    let edited_x = editor.doc.entities[1].components["prism_engine::scene::LocalTransform"]
        ["position"][0]
        .as_f64()
        .unwrap();
    assert!((edited_x - 1.0).abs() < 1e-4);
    assert!(editor.undo.can_undo());

    let undo_rect = editor
        .tree
        .node(
            editor
                .tree
                .node_by_key("toolbar:undo".into_node_key())
                .unwrap(),
        )
        .unwrap()
        .computed_rect;
    let u_center = Vec2::new(
        undo_rect.x + undo_rect.w * 0.5,
        undo_rect.y + undo_rect.h * 0.5,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: u_center,
            primary_down: true,
            primary_just_pressed: true,
            ..Default::default()
        },
        0.016,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: u_center,
            primary_just_released: true,
            ..Default::default()
        },
        0.016,
    );

    let undone_x = editor.doc.entities[1].components["prism_engine::scene::LocalTransform"]
        ["position"][0]
        .as_f64()
        .unwrap();
    assert!((undone_x - 0.0).abs() < 1e-4);
}

#[test]
fn doc_command_create_and_rename_undo_redo_roundtrip() {
    let mut editor = EditorUiState::default();
    let new_id = editor.doc.next_entity_id();
    editor.apply_commands(vec![
        EditorCommand::Doc(DocCommand::CreateEntity {
            id: new_id,
            name: "Player".to_string(),
            parent: Some(1),
        }),
        EditorCommand::Doc(DocCommand::RenameEntity {
            id: new_id,
            old_name: "Player".to_string(),
            new_name: "Hero".to_string(),
        }),
    ]);
    assert_eq!(editor.doc.entities.len(), 4);
    assert_eq!(editor.doc.entities[3].name, "Hero");

    editor.apply_commands(vec![EditorCommand::Undo]);
    assert_eq!(editor.doc.entities[3].name, "Player");

    editor.apply_commands(vec![EditorCommand::Undo]);
    assert_eq!(editor.doc.entities.len(), 3);

    editor.apply_commands(vec![EditorCommand::Redo, EditorCommand::Redo]);
    assert_eq!(editor.doc.entities.len(), 4);
    assert_eq!(editor.doc.entities[3].name, "Hero");
}

#[test]
fn dynamic_panel_registration_updates_menus_and_toggle_command() {
    struct ConsolePanel;
    impl EditorPanel for ConsolePanel {
        fn id(&self) -> &'static str {
            "console"
        }
        fn title_key(&self) -> &'static str {
            "Console"
        }
        fn view(&self, _ctx: &PanelViewCtx, ui: &mut UiContext) {
            ui.mount(label("Console"));
        }
    }

    let mut editor = EditorUiState::default();
    editor.register_panel(Box::new(ConsolePanel));
    let menus = editor.menus();
    let window_menu = menus.iter().find(|m| m.id == "window").unwrap();
    assert!(window_menu
        .entries
        .iter()
        .any(|e| matches!(e, MenuEntry::Checkbox { command, .. } if command == "window.console")));

    editor.apply_menu_actions(vec![MenuAction::Command("window.console".to_string())]);
    assert!(editor.window_layout.is_window_open(&"console".into()));
}

#[test]
fn engine_draw_list_conversion_preserves_viewport_and_text() {
    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let packet = bridge::to_ui_overlay(&editor.draw_list);
    assert!(packet.quads.iter().any(|q| q.texture == Some(0)));
    assert!(packet.texts.iter().any(|t| t.content == "Prisma Editor"));
}

#[test]
fn submitting_the_editor_draw_list_does_not_erase_engine_ui() {
    use prism_engine::ui::{UiDrawList as EngineUiDrawList, UiQuad};

    let mut world = prism_engine::ecs::World::new();
    let mut engine_list = EngineUiDrawList::default();
    engine_list.push_quad(UiQuad {
        rect: [0.0, 0.0, 10.0, 10.0],
        color: [1.0, 0.0, 0.0, 1.0],
        ..Default::default()
    });
    world.insert_resource(engine_list);

    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    bridge::submit_draw_list(&mut world, &editor.draw_list);

    let list = world
        .get_resource::<EngineUiDrawList>()
        .expect("draw list resource exists");
    assert!(list.quads().count() > 1);
    assert!(list.texts().any(|t| t.content == "Prisma Editor"));
    assert!(list.quads().any(|q| q.color == [1.0, 0.0, 0.0, 1.0]));
}

#[test]
fn editor_pointer_input_comes_from_the_engine_ui_state() {
    let mut world = prism_engine::ecs::World::new();
    let empty = bridge::read_engine_input(&world, 0.0);
    assert_eq!(empty.pointer_pos, Vec2::ZERO);
    assert!(!empty.primary_down);

    world.insert_resource(prism_engine::ui::UiInputState {
        cursor_pos: [321.0, 123.0],
        left_clicked: true,
        left_held: true,
        scroll_delta: [0.0, 2.0],
        shift_held: true,
        pressed_keys: vec![prism_engine::input::KeyCode::Escape],
        ..Default::default()
    });
    let input = bridge::read_engine_input(&world, 0.5);
    assert_eq!(input.pointer_pos, Vec2::new(321.0, 123.0));
    assert!(input.primary_down);
    assert!(input.primary_just_pressed);
    assert!(!input.primary_just_released);
    assert_eq!(input.scroll_delta, Vec2::new(0.0, 2.0));
    assert!(input.shift_held);
    assert!(!input.ctrl_held);
    assert!(input.escape_pressed);
    assert_eq!(input.time_seconds, 0.5);
}

#[test]
fn engine_pointer_state_reaches_the_ui_tree() {
    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let rect = editor
        .tree
        .node(
            editor
                .tree
                .node_by_key("toolbar:play".into_node_key())
                .expect("play button exists"),
        )
        .unwrap()
        .computed_rect;
    let center = [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5];

    let mut world = prism_engine::ecs::World::new();
    world.insert_resource(prism_engine::ui::UiInputState {
        cursor_pos: center,
        left_clicked: true,
        left_held: true,
        ..Default::default()
    });
    let press = bridge::read_engine_input(&world, 0.0);
    editor.build_and_step(Vec2::new(1280.0, 720.0), &press, 0.016);

    world.insert_resource(prism_engine::ui::UiInputState {
        cursor_pos: center,
        left_released: true,
        ..Default::default()
    });
    let release = bridge::read_engine_input(&world, 0.1);
    let actions = editor.build_and_step(Vec2::new(1280.0, 720.0), &release, 0.016);

    assert!(actions
        .iter()
        .any(|a| matches!(a, UiAction::Toggled { .. } | UiAction::Clicked(_))));
    assert!(editor.session.playing);
}

#[test]
fn menu_actions_switch_theme_language_and_open_tool_windows() {
    let mut editor = EditorUiState::default();
    assert_eq!(editor.theme.preset(), ThemePreset::Dark);

    editor.apply_menu_actions(vec![
        MenuAction::Command("view.theme.light".into()),
        MenuAction::Command("view.lang.zh-CN".into()),
        MenuAction::Command("view.grid".into()),
        MenuAction::Command("window.console".into()),
        MenuAction::Command("window.profiler".into()),
    ]);

    assert_eq!(editor.theme.preset(), ThemePreset::Light);
    assert_eq!(editor.i18n.locale, Locale::ZhCn);
    assert!(editor.session.show_grid);
    assert!(editor.window_layout.is_window_open(&"console".into()));
    assert!(editor.window_layout.is_window_open(&"profiler".into()));

    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    assert!(!editor.draw_list.commands.is_empty());

    editor.apply_menu_actions(vec![MenuAction::Command("file.exit".into())]);
    assert!(editor.exit_requested);
}

#[test]
fn profiler_and_frame_debugger_pause_step_and_export_deeptrace() {
    let mut editor = EditorUiState::default();
    editor.apply_menu_actions(vec![
        MenuAction::Command("window.profiler".into()),
        MenuAction::Command("window.frame_debugger".into()),
    ]);
    assert!(editor.window_layout.is_window_open(&"profiler".into()));
    assert!(editor
        .window_layout
        .is_window_open(&"frame_debugger".into()));

    editor.apply_commands(vec![EditorCommand::ToggleDeepTrace]);
    assert!(editor.profiler.deeptrace_enabled);
    assert!(prism_engine::util::timing::is_live_trace_enabled());
    prism_engine::util::timing::set_live_trace_enabled(false);

    editor
        .profiler
        .push_trace_spans(vec![prism_engine::util::timing::TraceSpan {
            frame: 7,
            thread_id: 1,
            thread_name: "main".to_string(),
            name: "editor::tick",
            start_ms: 10.0,
            duration_ms: 1.25,
            depth: 0,
            detail: "ok".to_string(),
        }]);
    assert_eq!(editor.profiler.available_frames(), vec![7]);
    assert_eq!(editor.profiler.filtered_spans().len(), 1);

    editor.apply_commands(vec![EditorCommand::CaptureFrameDebugger]);
    assert!(editor.simulation_paused);
    assert!(editor.frame_debugger.capture_requested);

    editor.apply_commands(vec![EditorCommand::StepProjectFrame]);
    assert!(editor.simulation_paused);
    assert_eq!(editor.step_frames_pending, 1);

    editor.apply_commands(vec![EditorCommand::ToggleProjectPause]);
    assert!(!editor.simulation_paused);

    editor.apply_commands(vec![
        EditorCommand::SetDebuggerMaterialOverride(Some(prism_app::MaterialOverride::Normal)),
        EditorCommand::ToggleDebuggerPassBypass("gtao".to_string()),
        EditorCommand::ToggleDebuggerFreezeTemporal,
        EditorCommand::ToggleDebuggerPessimisticBarrier,
    ]);
    assert_eq!(
        editor.frame_debugger.debug_control.material_override,
        Some(prism_app::MaterialOverride::Normal)
    );
    assert!(editor.frame_debugger.is_pass_bypassed("gtao"));
    assert!(editor.frame_debugger.debug_control.freeze_temporal);
    assert!(editor.frame_debugger.debug_control.pessimistic_barrier);

    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    assert!(!editor.draw_list.commands.is_empty());

    editor.apply_commands(vec![EditorCommand::ResetDebuggerOverrides]);
    assert_eq!(editor.frame_debugger.debug_control.material_override, None);
    assert!(!editor.frame_debugger.is_pass_bypassed("gtao"));
    assert!(!editor.frame_debugger.debug_control.freeze_temporal);
    assert!(!editor.frame_debugger.debug_control.pessimistic_barrier);
}

#[test]
fn editor_profiler_graphic_and_memory_modes_record_hitches_and_render() {
    use crate::panels::profiler::{EditorFrameTimings, MemorySnapshot, ProfilerTab};

    let mut editor = EditorUiState::default();
    editor.apply_menu_actions(vec![MenuAction::Command("window.profiler".into())]);

    editor.profiler.record_editor_frame(EditorFrameTimings {
        tick_ms: 21.5,
        ui_build_ms: 14.2,
        ui_layout_ms: 3.1,
        ui_input_ms: 1.0,
        ui_draw_list_ms: 2.2,
        bridge_submit_ms: 1.0,
        ui_nodes: 320,
        draw_commands: 640,
        open_windows: 5,
        idle_skipped: false,
        active_animations: false,
    });
    assert_eq!(editor.profiler.hitch_count, 1);
    assert_eq!(editor.profiler.recent_hitches.len(), 1);
    assert_eq!(editor.profiler.recent_hitches[0].dominant_phase, "ui_build");

    editor.profiler.record_memory(MemorySnapshot {
        process_rss_bytes: None,
        entities: 3,
        assets: 4,
        undo_depth: 1,
        redo_depth: 0,
        ui_nodes: 320,
        draw_commands: 640,
        deeptrace_spans: 12,
    });
    assert_eq!(editor.profiler.memory.entities, 3);

    for tab in [
        ProfilerTab::EditorProfiler,
        ProfilerTab::Graphic,
        ProfilerTab::Memory,
    ] {
        editor.apply_commands(vec![EditorCommand::SetProfilerTab(tab)]);
        editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
        assert!(!editor.draw_list.commands.is_empty());
    }

    editor.apply_commands(vec![EditorCommand::ClearEditorHitches]);
    assert_eq!(editor.profiler.hitch_count, 0);
    assert!(editor.profiler.recent_hitches.is_empty());
}

#[test]
fn debug_stats_toolbar_toggle_and_standalone_window_work() {
    let mut editor = EditorUiState::default();
    assert!(editor.session.show_toolbar_stats);

    editor.apply_commands(vec![EditorCommand::ToggleToolbarStats]);
    assert!(!editor.session.show_toolbar_stats);

    editor.apply_menu_actions(vec![MenuAction::Command("view.stats_bar".into())]);
    assert!(editor.session.show_toolbar_stats);

    editor.apply_commands(vec![EditorCommand::OpenWindow(WindowId::from(
        "debug_stats",
    ))]);
    assert!(editor.window_layout.is_window_open(&"debug_stats".into()));

    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    assert!(!editor.draw_list.commands.is_empty());
}

#[test]
fn every_enabled_menu_entry_is_wired() {
    fn collect_enabled_commands(entries: &[MenuEntry], out: &mut Vec<String>) {
        for entry in entries {
            match entry {
                MenuEntry::Item {
                    command, enabled, ..
                }
                | MenuEntry::Checkbox {
                    command, enabled, ..
                } if *enabled => out.push(command.clone()),
                MenuEntry::Submenu { entries, .. } => collect_enabled_commands(entries, out),
                _ => {}
            }
        }
    }

    let editor = EditorUiState::default();
    let mut enabled_cmds = Vec::new();
    for menu in editor.menus() {
        collect_enabled_commands(&menu.entries, &mut enabled_cmds);
    }
    assert!(!enabled_cmds.is_empty());
    for cmd in enabled_cmds {
        let translated =
            crate::menus::menu_actions_to_commands(vec![MenuAction::Command(cmd.clone())]);
        assert!(
            !translated.is_empty(),
            "enabled menu command '{cmd}' is not wired in menu_actions_to_commands"
        );
    }
}

#[test]
fn dpi_scale_scales_screen_input_and_emitted_draw_commands() {
    let mut world = prism_engine::ecs::World::new();
    world.insert_resource(prism_engine::ui::ScreenSize::new(2560, 1600));
    world.insert_resource(prism_engine::ui::UiDpiScale(2.0));
    world.insert_resource(prism_engine::ui::UiInputState {
        cursor_pos: [200.0, 100.0],
        ..Default::default()
    });

    assert_eq!(bridge::screen_size(&world), Vec2::new(1280.0, 800.0));
    let input = bridge::read_engine_input(&world, 0.0);
    assert_eq!(input.pointer_pos, Vec2::new(100.0, 50.0));

    let mut editor = EditorUiState::default();
    let logical_screen = bridge::screen_size(&world);
    editor.build_and_step(logical_screen, &input, 0.016);
    bridge::submit_draw_list(&mut world, &editor.draw_list);

    let list = world
        .get_resource::<prism_engine::ui::UiDrawList>()
        .expect("draw list submitted");
    let has_scaled_text = list.items.iter().any(|item| match item {
        prism_engine::ui::UiDrawItem::Text(t) => t.font_size > 20.0,
        _ => false,
    });
    assert!(has_scaled_text, "text font_size should be scaled by 2.0");

    editor.apply_menu_actions(vec![MenuAction::Command("view.scale.1.5".into())]);
    assert_eq!(editor.session.ui_scale_override, Some(1.5));
    assert_eq!(
        bridge::resolve_ui_scale(&world, editor.session.ui_scale_override),
        1.5
    );
    editor.apply_menu_actions(vec![MenuAction::Command("view.scale.auto".into())]);
    assert_eq!(editor.session.ui_scale_override, None);
    assert_eq!(
        bridge::resolve_ui_scale(&world, editor.session.ui_scale_override),
        2.0
    );
}

#[test]
fn checkbox_menu_toggled_actions_apply_and_toggle_windows() {
    let mut editor = EditorUiState::default();
    editor.apply_menu_actions(vec![
        MenuAction::Toggled {
            command: "view.theme.light".into(),
            value: true,
        },
        MenuAction::Toggled {
            command: "view.lang.zh-CN".into(),
            value: true,
        },
        MenuAction::Toggled {
            command: "view.scale.1.5".into(),
            value: true,
        },
        MenuAction::Toggled {
            command: "view.stats_bar".into(),
            value: false,
        },
        MenuAction::Toggled {
            command: "window.profiler".into(),
            value: true,
        },
    ]);

    assert_eq!(editor.theme.preset(), ThemePreset::Light);
    assert_eq!(editor.i18n.locale, Locale::ZhCn);
    assert_eq!(editor.session.ui_scale_override, Some(1.5));
    assert!(!editor.session.show_toolbar_stats);
    assert!(editor.window_layout.is_window_open(&"profiler".into()));

    editor.apply_menu_actions(vec![MenuAction::Toggled {
        command: "window.profiler".into(),
        value: false,
    }]);
    assert!(!editor.window_layout.is_window_open(&"profiler".into()));
}

#[test]
fn profiler_chart_click_selects_frame_pauses_live_and_inspects_detail() {
    let mut editor = EditorUiState::default();
    editor.apply_menu_actions(vec![MenuAction::Toggled {
        command: "window.profiler".into(),
        value: true,
    }]);

    for seq in 1..=3_u64 {
        editor.profiler.push_stats(&prism_app::RenderStats {
            render_seq: seq,
            frame_time_ms: seq as f32 * 5.0,
            fps: 60.0,
            gpu_timings: Some(prism_app::GpuTimings {
                supported: true,
                frame_ms: seq as f32 * 3.0,
                total_ms: seq as f32 * 3.0,
                passes: vec![prism_app::PassTiming {
                    name: format!("pass_{seq}"),
                    ms: seq as f32 * 3.0,
                }],
            }),
            ..Default::default()
        });
    }
    assert_eq!(editor.profiler.history.len(), 3);
    assert!(editor.profiler.live);

    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let slot_node = editor
        .tree
        .node_by_key(("prof:frame_slot", 1_u64).into_node_key())
        .expect("chart frame slot exists");
    let slot_rect = editor.tree.node(slot_node).unwrap().computed_rect;
    let center = Vec2::new(
        slot_rect.x + slot_rect.w * 0.5,
        slot_rect.y + slot_rect.h * 0.5,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: center,
            primary_down: true,
            primary_just_pressed: true,
            ..Default::default()
        },
        0.016,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: center,
            primary_just_released: true,
            ..Default::default()
        },
        0.016,
    );

    assert_eq!(editor.profiler.selected_frame, Some(1));
    assert!(!editor.profiler.live);
    let sample = editor
        .profiler
        .inspected_sample()
        .expect("inspected sample");
    assert_eq!(sample.render_seq, 2);
    assert_eq!(sample.gpu_passes[0].name, "pass_2");

    editor.apply_commands(vec![EditorCommand::StepProfilerHistoryFrame(1)]);
    assert_eq!(editor.profiler.selected_frame, Some(2));
    assert_eq!(editor.profiler.inspected_sample().unwrap().render_seq, 3);

    editor.apply_commands(vec![EditorCommand::SelectProfilerHistoryFrame(None)]);
    assert_eq!(editor.profiler.selected_frame, None);
    assert!(editor.profiler.live);
}

#[test]
fn bridge_text_committed_tooltip_dwell_and_console_filter_work() {
    let mut world = prism_engine::ecs::World::new();
    world.insert_resource(prism_engine::ui::UiInputState {
        pressed_keys: vec![
            prism_engine::input::KeyCode::KeyW,
            prism_engine::input::KeyCode::Digit3,
        ],
        shift_held: true,
        ctrl_held: false,
        ..Default::default()
    });
    let ui_in = bridge::read_engine_input(&world, 0.0);
    assert_eq!(ui_in.text_committed, "W#");
    assert!(ui_in.pressed_keys.contains(&UiKey::Char('3')));

    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let play_node = editor
        .tree
        .node_by_key("toolbar:play".into_node_key())
        .expect("play button exists");
    let play_rect = editor.tree.node(play_node).unwrap().computed_rect;
    let center = Vec2::new(
        play_rect.x + play_rect.w * 0.5,
        play_rect.y + play_rect.h * 0.5,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: center,
            ..Default::default()
        },
        0.016,
    );
    assert!(editor.tree.step_animations(0.25));
    assert!(editor.tree.active_tooltip().is_none());
    let _ = editor.tree.step_animations(0.25);
    assert!(editor.tree.active_tooltip().is_some());

    editor.apply_commands(vec![
        EditorCommand::SetAssetSearchQuery("slang".into()),
        EditorCommand::ConsoleToggleInfo,
        EditorCommand::ConsoleClear,
    ]);
    assert_eq!(editor.session.asset_search_query, "slang");
    assert!(!editor.session.console_show_info);
    assert!(editor.session.console_logs.is_empty());
}

#[test]
fn hci_text_navigation_status_bar_and_panel_quick_actions() {
    let mut tree = prism_ui::tree::UiTree::new();
    tree.begin_frame();
    let mut ctx = UiContext::new(&mut tree);
    ctx.mount(prism_ui::prelude::text_field("tf", "abcd", "hint"));
    tree.compute_layout(Vec2::new(400.0, 100.0));
    let rect = tree
        .node(tree.node_by_key("tf".into_node_key()).unwrap())
        .unwrap()
        .computed_rect;
    let center = Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    let _ = tree.process_input(&UiInput {
        pointer_pos: center,
        primary_just_pressed: true,
        ..Default::default()
    });
    assert!(tree.is_text_input_focused());
    let actions = tree.process_input(&UiInput {
        pointer_pos: center,
        pressed_keys: vec![UiKey::Home, UiKey::ArrowRight, UiKey::Delete],
        ..Default::default()
    });
    assert!(actions.iter().any(|a| matches!(
        a,
        UiAction::TextChanged { text, .. } if text == "acd"
    )));
    let _ = tree.process_input(&UiInput {
        pointer_pos: center,
        pressed_keys: vec![UiKey::Enter],
        ..Default::default()
    });
    assert!(!tree.is_text_input_focused());

    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let initial_count = editor.doc.entities.len();

    let add_rect = editor
        .tree
        .node(
            editor
                .tree
                .node_by_key("hierarchy:add".into_node_key())
                .expect("hierarchy add button"),
        )
        .unwrap()
        .computed_rect;
    let add_center = Vec2::new(add_rect.x + add_rect.w * 0.5, add_rect.y + add_rect.h * 0.5);
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: add_center,
            primary_down: true,
            primary_just_pressed: true,
            ..Default::default()
        },
        0.016,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: add_center,
            primary_just_released: true,
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(editor.doc.entities.len(), initial_count + 1);

    editor.apply_commands(vec![EditorCommand::SetSearchQuery("cam".into())]);
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let clear_rect = editor
        .tree
        .node(
            editor
                .tree
                .node_by_key("hierarchy:clear_search".into_node_key())
                .expect("hierarchy clear button"),
        )
        .unwrap()
        .computed_rect;
    let clear_center = Vec2::new(
        clear_rect.x + clear_rect.w * 0.5,
        clear_rect.y + clear_rect.h * 0.5,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: clear_center,
            primary_down: true,
            primary_just_pressed: true,
            ..Default::default()
        },
        0.016,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: clear_center,
            primary_just_released: true,
            ..Default::default()
        },
        0.016,
    );
    assert!(editor.session.search_query.is_empty());

    let selected = editor.doc.selected_entity;
    let view_ctx = crate::panels::PanelViewCtx {
        doc: &editor.doc,
        session: &editor.session,
        theme: &editor.theme,
        i18n: &editor.i18n,
        icons: &editor.icons,
        viewport_size: Vec2::new(1280.0, 720.0),
    };
    let mut cmds = Vec::new();
    let mut inspector_panel = crate::panels::inspector_panel::InspectorPanel;
    crate::panels::EditorPanel::handle_action(
        &mut inspector_panel,
        &UiAction::TextChanged {
            key: "inspector:rename".into_node_key(),
            text: "RenamedEntity".into(),
        },
        &view_ctx,
        &mut cmds,
    );
    editor.apply_commands(cmds);
    assert_eq!(
        editor
            .doc
            .entities
            .iter()
            .find(|e| e.id == selected)
            .map(|e| e.name.as_str()),
        Some("RenamedEntity")
    );

    let before_grid = editor.session.show_grid;
    let before_gizmos = editor.session.show_gizmos;
    for key_str in ["toolbar:grid", "toolbar:gizmos", "toolbar:pause"] {
        if let Some(cmd) =
            crate::widgets::toolbar_action_to_command(&UiAction::Clicked(key_str.into_node_key()))
        {
            editor.apply_commands(vec![cmd]);
        }
    }
    assert_ne!(editor.session.show_grid, before_grid);
    assert_ne!(editor.session.show_gizmos, before_gizmos);
}

#[test]
fn viewport_hud_assets_filter_and_global_shortcuts_work() {
    let mut editor = EditorUiState::default();
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);

    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pressed_keys: vec![UiKey::Char('e')],
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(editor.session.gizmo_mode, crate::state::GizmoMode::Rotate);

    let before_grid = editor.session.show_grid;
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pressed_keys: vec![UiKey::Char('r'), UiKey::Char('g')],
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(editor.session.gizmo_mode, crate::state::GizmoMode::Scale);
    assert_ne!(editor.session.show_grid, before_grid);

    let search_rect = editor
        .tree
        .node(
            editor
                .tree
                .node_by_key("hierarchy:search".into_node_key())
                .expect("hierarchy search input"),
        )
        .unwrap()
        .computed_rect;
    let search_center = Vec2::new(
        search_rect.x + search_rect.w * 0.5,
        search_rect.y + search_rect.h * 0.5,
    );
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: search_center,
            primary_down: true,
            primary_just_pressed: true,
            ..Default::default()
        },
        0.016,
    );
    assert!(editor.tree.is_text_input_focused());
    editor.build_and_step(
        Vec2::new(1280.0, 720.0),
        &UiInput {
            pointer_pos: search_center,
            pressed_keys: vec![UiKey::Char('w')],
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(editor.session.gizmo_mode, crate::state::GizmoMode::Scale);

    let view_ctx = crate::panels::PanelViewCtx {
        doc: &editor.doc,
        session: &editor.session,
        theme: &editor.theme,
        i18n: &editor.i18n,
        icons: &editor.icons,
        viewport_size: Vec2::new(1280.0, 720.0),
    };
    let mut cmds = Vec::new();
    let mut vp_panel = crate::panels::viewport::ViewportPanel;
    crate::panels::EditorPanel::handle_action(
        &mut vp_panel,
        &UiAction::Clicked("viewport:gizmo_move".into_node_key()),
        &view_ctx,
        &mut cmds,
    );
    editor.apply_commands(cmds);
    assert_eq!(
        editor.session.gizmo_mode,
        crate::state::GizmoMode::Translate
    );

    editor.apply_commands(vec![EditorCommand::SetAssetSearchQuery("shader".into())]);
    let view_ctx = crate::panels::PanelViewCtx {
        doc: &editor.doc,
        session: &editor.session,
        theme: &editor.theme,
        i18n: &editor.i18n,
        icons: &editor.icons,
        viewport_size: Vec2::new(1280.0, 720.0),
    };
    let mut cmds = Vec::new();
    let mut assets_panel = crate::panels::assets::AssetsPanel;
    crate::panels::EditorPanel::handle_action(
        &mut assets_panel,
        &UiAction::Clicked("assets:clear_search".into_node_key()),
        &view_ctx,
        &mut cmds,
    );
    editor.apply_commands(cmds);
    assert!(editor.session.asset_search_query.is_empty());
}

#[test]
fn profiler_chart_emits_polylines_and_bridge_renders_lines_and_hollow_borders() {
    let mut editor = EditorUiState::default();
    editor.apply_menu_actions(vec![MenuAction::Toggled {
        command: "window.profiler".into(),
        value: true,
    }]);
    for seq in 1..=4_u64 {
        editor.profiler.push_stats(&prism_app::RenderStats {
            render_seq: seq,
            frame_time_ms: 10.0 + seq as f32 * 4.0,
            fps: 60.0,
            gpu_timings: Some(prism_app::GpuTimings {
                supported: true,
                frame_ms: seq as f32 * 3.0,
                total_ms: seq as f32 * 3.0,
                passes: vec![],
            }),
            ..Default::default()
        });
    }
    editor.build_and_step(Vec2::new(1280.0, 720.0), &UiInput::default(), 0.016);
    let mut list = UiDrawList::default();
    editor.tree.build_draw_list(&mut list);
    assert!(list
        .commands
        .iter()
        .any(|c| matches!(c, UiDrawCommand::Line { .. })));

    let mut line_only = UiDrawList::default();
    line_only.commands.push(UiDrawCommand::Line {
        a: Vec2::new(10.0, 20.0),
        b: Vec2::new(30.0, 40.0),
        color: Color::rgb(0.28, 0.85, 0.48),
        width: 2.0,
    });
    let line_overlay = bridge::to_ui_overlay_scaled(&line_only, 1.0);
    assert!(line_overlay.quads.len() > 2);

    let mut hollow = UiDrawList::default();
    hollow.commands.push(UiDrawCommand::Quad {
        rect: Rect::new(0.0, 0.0, 100.0, 50.0),
        color: Color::TRANSPARENT,
        border_color: Color::rgb(1.0, 0.0, 0.0),
        border_width: 2.0,
        radius: 0.0,
        texture: None,
        material: None,
    });
    let hollow_overlay = bridge::to_ui_overlay_scaled(&hollow, 1.0);
    assert_eq!(hollow_overlay.quads.len(), 4);
}
