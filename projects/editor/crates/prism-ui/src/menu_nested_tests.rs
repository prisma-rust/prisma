//! Geometry of multi-level menus: each nested panel opens beside its row.
//!
//! Depth is a layout concern, so these assert rects rather than pixels: a
//! third-level panel that lands on top of its parent is unusable no matter how
//! it is coloured.

use glam::Vec2;

use super::*;
use crate::style::Rect;
use crate::tree::{UiInput, UiTree};

/// A four-level chain: File > New > From Template > Samples.
fn deep_menus() -> Vec<Menu> {
    vec![Menu::new("file", "File").items(vec![
        MenuEntry::item("Save", "file.save"),
        MenuEntry::submenu(
            "New",
            vec![
                MenuEntry::item("Scene", "file.new.scene"),
                MenuEntry::submenu(
                    "From Template",
                    vec![
                        MenuEntry::item("Empty 3D", "file.new.tpl.empty3d"),
                        MenuEntry::submenu(
                            "Samples",
                            vec![
                                MenuEntry::item("Cube", "file.new.sample.cube"),
                                MenuEntry::item("Voxel", "file.new.sample.voxel"),
                            ],
                        ),
                    ],
                ),
            ],
        ),
    ])]
}

fn build(tree: &mut UiTree, state: &MenuState, viewport: Vec2) {
    let theme = Theme::dark();
    tree.begin_frame();
    {
        let mut ctx = UiContext::new(tree);
        let root = ctx.mount(
            crate::elements::col()
                .size(Length::Px(viewport.x), Length::Px(viewport.y))
                .bg(theme.bg),
        );
        ctx.with_parent(root, |ctx| {
            MenuBar::new(theme, viewport)
                .menus(deep_menus())
                .mount(ctx, state);
        });
    }
    tree.compute_layout(viewport);
}

/// Advance one frame with no hover: rebuild so pending state lands on screen.
fn settle(tree: &mut UiTree, state: &mut MenuState, viewport: Vec2) {
    build(tree, state, viewport);
}

/// Hover a row, resolve the branch, then rebuild — the sequence a real frame runs.
fn hover_frame(tree: &mut UiTree, state: &mut MenuState, viewport: Vec2, scope: &str, label: &str) {
    let key = submenu_row_key(scope, label);
    let id = tree.node_by_key(key).expect("submenu row exists");
    let rect = tree.node(id).unwrap().computed_rect;
    tree.process_input(&UiInput {
        pointer_pos: Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
        ..Default::default()
    });
    let menus = deep_menus();
    state.sync_hover(tree, |id| {
        menus
            .iter()
            .find(|menu| menu.id == id)
            .map(|menu| menu.entries.clone())
    });
    build(tree, state, viewport);
}

/// Hover a plain item inside a panel and resolve, without rebuilding.
fn hover_item(tree: &mut UiTree, state: &mut MenuState, scope: &str, command: &str) {
    let key = MenuNodeKey::item_key(scope, command);
    let id = tree.node_by_key(key).expect("item exists");
    let rect = tree.node(id).unwrap().computed_rect;
    tree.process_input(&UiInput {
        pointer_pos: Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
        ..Default::default()
    });
    let menus = deep_menus();
    state.sync_hover(tree, |id| {
        menus
            .iter()
            .find(|menu| menu.id == id)
            .map(|menu| menu.entries.clone())
    });
}

fn rect(tree: &UiTree, key: NodeKey) -> crate::style::Rect {
    let id = tree.node_by_key(key).expect("node exists");
    tree.node(id).unwrap().computed_rect
}

fn panel(scope: &str) -> NodeKey {
    ("menu", "dropdown", scope).into_node_key()
}

/// A nested panel's first item sits on the row that opened it, so the frame
/// starts one panel inset above the row.
fn assert_first_item_on_row(panel: Rect, row: Rect) {
    let inset = Theme::dark().menu_dropdown_padding.top;
    assert!(
        (panel.y - (row.y - inset)).abs() < 0.5,
        "a nested panel starts one inset ({inset}) above its row so its first \
         item lands on the row's top: panel={panel:?} row={row:?}"
    );
}

#[test]
fn nested_panels_open_to_the_right_of_their_row() {
    let viewport = Vec2::new(1280.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();

    settle(&mut tree, &mut state, viewport);
    assert!(tree.node_by_key(panel("file")).is_some());

    hover_frame(&mut tree, &mut state, viewport, "file", "New");
    let row2 = rect(&tree, submenu_row_key("file", "New"));
    let l2 = rect(&tree, panel("file/New"));
    assert!(
        l2.x >= row2.x + row2.w - 0.5,
        "level 2 must open at its row's right edge: panel={l2:?} row={row2:?}"
    );
    assert_first_item_on_row(l2, row2);

    hover_frame(&mut tree, &mut state, viewport, "file/New", "From Template");
    let row3 = rect(&tree, submenu_row_key("file/New", "From Template"));
    let l3 = rect(&tree, panel("file/New/From Template"));
    assert!(
        l3.x >= row3.x + row3.w - 0.5,
        "level 3 must open at its row's right edge: panel={l3:?} row={row3:?}"
    );
    assert_first_item_on_row(l3, row3);

    hover_frame(
        &mut tree,
        &mut state,
        viewport,
        "file/New/From Template",
        "Samples",
    );
    let row4 = rect(&tree, submenu_row_key("file/New/From Template", "Samples"));
    let l4 = rect(&tree, panel("file/New/From Template/Samples"));
    assert!(
        l4.x >= row4.x + row4.w - 0.5,
        "level 4 must open at its row's right edge: panel={l4:?} row={row4:?}"
    );
    assert_first_item_on_row(l4, row4);

    for (name, p) in [("l2", l2), ("l3", l3), ("l4", l4)] {
        assert!(
            p.x >= 0.0 && p.x + p.w <= viewport.x + 0.5,
            "{name} must stay on screen: {p:?}"
        );
        assert!(
            p.h < viewport.y * 0.5,
            "{name} must size to its items: {p:?}"
        );
    }
}

#[test]
fn a_panel_that_would_leave_the_window_flips_left() {
    let viewport = Vec2::new(420.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();

    settle(&mut tree, &mut state, viewport);
    hover_frame(&mut tree, &mut state, viewport, "file", "New");
    hover_frame(&mut tree, &mut state, viewport, "file/New", "From Template");

    let l3 = rect(&tree, panel("file/New/From Template"));
    assert!(
        l3.x + l3.w <= viewport.x + 0.5,
        "a panel that would overflow must flip: {l3:?}"
    );
}

#[test]
fn hovering_a_deeper_item_keeps_the_branch_open() {
    let viewport = Vec2::new(1280.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();

    settle(&mut tree, &mut state, viewport);
    hover_frame(&mut tree, &mut state, viewport, "file", "New");

    hover_item(&mut tree, &mut state, "file/New", "file.new.scene");
    assert_eq!(
        state.submenu_branch(),
        ["New".to_string()],
        "hovering a child item must keep its panel open"
    );
}

#[test]
fn hovering_a_plain_row_closes_the_branch() {
    let viewport = Vec2::new(1280.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();

    settle(&mut tree, &mut state, viewport);
    hover_frame(&mut tree, &mut state, viewport, "file", "New");
    assert!(!state.submenu_branch().is_empty());

    hover_item(&mut tree, &mut state, "file", "file.save");
    assert!(
        state.submenu_branch().is_empty(),
        "hovering a plain row must collapse the branch"
    );
}

fn cone_menus() -> Vec<Menu> {
    vec![Menu::new("file", "File").items(vec![
        MenuEntry::submenu(
            "New",
            vec![
                MenuEntry::item("Scene", "file.new.scene"),
                MenuEntry::item("Prefab", "file.new.prefab"),
                MenuEntry::item("Material", "file.new.material"),
                MenuEntry::item("Shader", "file.new.shader"),
            ],
        ),
        MenuEntry::item("Open", "file.open"),
        MenuEntry::submenu("Recent", vec![MenuEntry::item("Last", "file.recent.last")]),
    ])]
}

fn build_cone(tree: &mut UiTree, state: &MenuState, viewport: Vec2) {
    let theme = Theme::dark();
    tree.begin_frame();
    {
        let mut ctx = UiContext::new(tree);
        let root = ctx.mount(
            crate::elements::col()
                .size(Length::Px(viewport.x), Length::Px(viewport.y))
                .bg(theme.bg),
        );
        ctx.with_parent(root, |ctx| {
            MenuBar::new(theme, viewport)
                .menus(cone_menus())
                .mount(ctx, state);
        });
    }
    tree.compute_layout(viewport);
}

fn step_cone(tree: &mut UiTree, state: &mut MenuState, viewport: Vec2, pointer_pos: Vec2, dt: f32) {
    tree.process_input(&UiInput {
        pointer_pos,
        ..Default::default()
    });
    let menus = cone_menus();
    state.sync_hover_timed(tree, dt, |id| {
        menus
            .iter()
            .find(|menu| menu.id == id)
            .map(|menu| menu.entries.clone())
    });
    build_cone(tree, state, viewport);
}

#[test]
fn prediction_cone_keeps_submenu_open_while_moving_diagonally_toward_it() {
    let viewport = Vec2::new(1280.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();
    build_cone(&mut tree, &state, viewport);

    let new_row = rect(&tree, submenu_row_key("file", "New"));
    let start = Vec2::new(new_row.x + new_row.w * 0.4, new_row.y + new_row.h * 0.5);
    step_cone(&mut tree, &mut state, viewport, start, 0.016);
    assert_eq!(state.submenu_branch(), ["New".to_string()]);

    let sub_panel = rect(&tree, panel("file/New"));
    let open_row = rect(&tree, MenuNodeKey::item_key("file", "file.open"));
    let mid = Vec2::new((start.x + sub_panel.x) * 0.5, open_row.y + open_row.h * 0.5);
    assert!(
        open_row.contains(mid),
        "midpoint {mid:?} must land on the sibling item {open_row:?}"
    );
    step_cone(&mut tree, &mut state, viewport, mid, 0.016);
    assert_eq!(
        state.submenu_branch(),
        ["New".to_string()],
        "moving diagonally inside the cone across a sibling item must keep New open"
    );

    let sub_item = rect(&tree, MenuNodeKey::item_key("file/New", "file.new.shader"));
    let dest = Vec2::new(sub_item.x + sub_item.w * 0.5, sub_item.y + sub_item.h * 0.5);
    step_cone(&mut tree, &mut state, viewport, dest, 0.016);
    assert_eq!(state.submenu_branch(), ["New".to_string()]);
}

#[test]
fn prediction_cone_switches_immediately_when_moving_out_of_triangle() {
    let viewport = Vec2::new(1280.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();
    build_cone(&mut tree, &state, viewport);

    let new_row = rect(&tree, submenu_row_key("file", "New"));
    let start = Vec2::new(new_row.x + new_row.w * 0.5, new_row.y + new_row.h * 0.5);
    step_cone(&mut tree, &mut state, viewport, start, 0.016);
    assert_eq!(state.submenu_branch(), ["New".to_string()]);

    let recent_row = rect(&tree, submenu_row_key("file", "Recent"));
    let straight_down = Vec2::new(start.x, recent_row.y + recent_row.h * 0.5);
    step_cone(&mut tree, &mut state, viewport, straight_down, 0.016);
    assert_eq!(
        state.submenu_branch(),
        ["Recent".to_string()],
        "moving straight down leaves the cone and must switch immediately"
    );
}

#[test]
fn prediction_cone_switches_after_300ms_dwell_when_stopped_inside_triangle() {
    let viewport = Vec2::new(1280.0, 720.0);
    let mut state = MenuState::default();
    state.open_menu("file");
    let mut tree = UiTree::new();
    build_cone(&mut tree, &state, viewport);

    let new_row = rect(&tree, submenu_row_key("file", "New"));
    let start = Vec2::new(new_row.x + new_row.w * 0.4, new_row.y + new_row.h * 0.5);
    step_cone(&mut tree, &mut state, viewport, start, 0.016);
    assert_eq!(state.submenu_branch(), ["New".to_string()]);

    let sub_panel = rect(&tree, panel("file/New"));
    let open_row = rect(&tree, MenuNodeKey::item_key("file", "file.open"));
    let inside = Vec2::new((start.x + sub_panel.x) * 0.5, open_row.y + open_row.h * 0.5);
    step_cone(&mut tree, &mut state, viewport, inside, 0.016);
    assert_eq!(state.submenu_branch(), ["New".to_string()]);

    step_cone(&mut tree, &mut state, viewport, inside, 0.25);
    assert_eq!(
        state.submenu_branch(),
        ["New".to_string()],
        "stopping inside the cone for 250ms must not switch yet"
    );

    step_cone(&mut tree, &mut state, viewport, inside, 0.05);
    assert!(
        state.submenu_branch().is_empty(),
        "stopping inside the cone for 300ms must switch to the hovered sibling item"
    );
}

#[test]
fn clicking_a_nested_submenu_item_emits_action_and_closes() {
    let viewport = Vec2::new(1280.0, 720.0);
    let menus = vec![Menu::new("window", "Window").item(MenuEntry::submenu(
        "Analysis",
        vec![MenuEntry::checkbox("Profiler", "window.profiler", false)],
    ))];
    let mut state = MenuState::default();
    state.open_menu("window");
    state.submenu_branch = vec!["Analysis".to_string()];

    let mut tree = UiTree::new();
    tree.begin_frame();
    {
        let mut ctx = UiContext::new(&mut tree);
        let root =
            ctx.mount(crate::elements::col().size(Length::Px(viewport.x), Length::Px(viewport.y)));
        ctx.with_parent(root, |ui| {
            MenuBar::new(Theme::dark(), viewport)
                .menus(menus)
                .mount(ui, &state);
        });
    }
    tree.compute_layout(viewport);

    let item_rect = rect(
        &tree,
        MenuNodeKey::item_key("window/Analysis", "window.profiler"),
    );
    let click_pos = Vec2::new(
        item_rect.x + item_rect.w * 0.5,
        item_rect.y + item_rect.h * 0.5,
    );
    let press = UiInput {
        pointer_pos: click_pos,
        primary_down: true,
        primary_just_pressed: true,
        ..Default::default()
    };
    let _ = tree.process_input(&press);
    let release = UiInput {
        pointer_pos: click_pos,
        primary_just_released: true,
        ..Default::default()
    };
    let ui_actions = tree.process_input(&release);
    let menu_actions = state.handle_actions(&ui_actions);
    assert_eq!(
        menu_actions,
        vec![
            MenuAction::Toggled {
                command: "window.profiler".to_string(),
                value: true,
            },
            MenuAction::OpenChanged(None),
        ]
    );
    assert!(!state.any_open());
}
