//! Bridge between `prism_ui` and the engine (`UiInputState`, `ScreenSize`, draw packets).

use glam::Vec2;
use prism_engine::ecs::World;
use prism_engine::ui::{ScreenSize, UiDpiScale, UiInputState};
use prism_ui::prelude::*;
use prism_ui_draw::{UiQuad, UiTextInput};

/// Resolve the active editor UI scale factor (`override_scale` or engine [`UiDpiScale`]).
pub fn resolve_ui_scale(world: &World, override_scale: Option<f32>) -> f32 {
    if let Some(s) = override_scale {
        if s.is_finite() && s > 0.0 {
            return s.clamp(0.5, 4.0);
        }
    }
    world
        .get_resource::<UiDpiScale>()
        .map_or(1.0, |d| d.effective())
}

/// Read logical screen dimensions (`physical_px / ui_scale`) from `World`.
pub fn screen_size_scaled(world: &World, ui_scale: f32) -> Vec2 {
    let s = if ui_scale.is_finite() && ui_scale > 0.0 {
        ui_scale
    } else {
        1.0
    };
    world
        .get_resource::<ScreenSize>()
        .map(|sz| Vec2::new(sz.width / s, sz.height / s))
        .unwrap_or(Vec2::new(1280.0 / s, 720.0 / s))
}

/// Read live logical screen dimensions from `World` using [`UiDpiScale`].
pub fn screen_size(world: &World) -> Vec2 {
    screen_size_scaled(world, resolve_ui_scale(world, None))
}

/// Sample the engine per-frame `UiInputState` into a logical-space `prism_ui::UiInput`.
pub fn read_engine_input_scaled(world: &World, time_seconds: f64, ui_scale: f32) -> UiInput {
    let Some(input) = world.get_resource::<UiInputState>() else {
        return UiInput {
            time_seconds,
            ..Default::default()
        };
    };
    let s = if ui_scale.is_finite() && ui_scale > 0.0 {
        ui_scale
    } else {
        1.0
    };
    let [mx, my] = input.cursor_pos;
    let pressed_keys: Vec<UiKey> = input
        .pressed_keys
        .iter()
        .filter_map(|key| map_key_code(*key))
        .collect();
    let escape_pressed = pressed_keys.contains(&UiKey::Escape);
    let backspace_pressed = pressed_keys.contains(&UiKey::Backspace);
    let mut text_committed = String::new();
    if !input.ctrl_held {
        for key in &input.pressed_keys {
            if let Some(ch) = key_to_committed_char(*key, input.shift_held) {
                text_committed.push(ch);
            }
        }
    }
    UiInput {
        pointer_pos: Vec2::new(mx / s, my / s),
        primary_down: input.left_held,
        primary_just_pressed: input.left_clicked,
        primary_just_released: input.left_released,
        secondary_just_pressed: input.right_clicked,
        scroll_delta: Vec2::new(input.scroll_delta[0], input.scroll_delta[1]),
        shift_held: input.shift_held,
        ctrl_held: input.ctrl_held,
        alt_held: false,
        text_committed,
        backspace_pressed,
        escape_pressed,
        pressed_keys,
        time_seconds,
    }
}

/// Sample `UiInputState` into logical `prism_ui::UiInput` using [`UiDpiScale`].
pub fn read_engine_input(world: &World, time_seconds: f64) -> UiInput {
    read_engine_input_scaled(world, time_seconds, resolve_ui_scale(world, None))
}

fn key_to_committed_char(key: prism_engine::input::KeyCode, shift: bool) -> Option<char> {
    use prism_engine::input::KeyCode;
    let base = match key {
        KeyCode::Space => return Some(' '),
        KeyCode::Digit0 => return Some(if shift { ')' } else { '0' }),
        KeyCode::Digit1 => return Some(if shift { '!' } else { '1' }),
        KeyCode::Digit2 => return Some(if shift { '@' } else { '2' }),
        KeyCode::Digit3 => return Some(if shift { '#' } else { '3' }),
        KeyCode::Digit4 => return Some(if shift { '$' } else { '4' }),
        KeyCode::Digit5 => return Some(if shift { '%' } else { '5' }),
        KeyCode::Digit6 => return Some(if shift { '^' } else { '6' }),
        KeyCode::Digit7 => return Some(if shift { '&' } else { '7' }),
        KeyCode::Digit8 => return Some(if shift { '*' } else { '8' }),
        KeyCode::Digit9 => return Some(if shift { '(' } else { '9' }),
        KeyCode::KeyA => 'a',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyW => 'w',
        KeyCode::Other(0xBD) => return Some(if shift { '_' } else { '-' }),
        KeyCode::Other(0xBE) => return Some(if shift { '>' } else { '.' }),
        KeyCode::Other(0xBF) => return Some(if shift { '?' } else { '/' }),
        KeyCode::Other(0xBC) => return Some(if shift { '<' } else { ',' }),
        KeyCode::Other(0xBB) => return Some(if shift { '+' } else { '=' }),
        KeyCode::Other(0xBA) => return Some(if shift { ':' } else { ';' }),
        KeyCode::Other(0xDC) => return Some(if shift { '|' } else { '\\' }),
        KeyCode::Other(code) if (b'A' as u32..=b'Z' as u32).contains(&code) => {
            (code as u8 as char).to_ascii_lowercase()
        }
        _ => return None,
    };
    Some(if shift {
        base.to_ascii_uppercase()
    } else {
        base
    })
}

fn map_key_code(key: prism_engine::input::KeyCode) -> Option<UiKey> {
    use prism_engine::input::KeyCode;
    Some(match key {
        KeyCode::Escape => UiKey::Escape,
        KeyCode::Tab => UiKey::Tab,
        KeyCode::Enter => UiKey::Enter,
        KeyCode::Space => UiKey::Space,
        KeyCode::ArrowUp => UiKey::ArrowUp,
        KeyCode::ArrowDown => UiKey::ArrowDown,
        KeyCode::ArrowLeft => UiKey::ArrowLeft,
        KeyCode::ArrowRight => UiKey::ArrowRight,
        KeyCode::Digit0 => UiKey::Char('0'),
        KeyCode::Digit1 => UiKey::Char('1'),
        KeyCode::Digit2 => UiKey::Char('2'),
        KeyCode::Digit3 => UiKey::Char('3'),
        KeyCode::Digit4 => UiKey::Char('4'),
        KeyCode::Digit5 => UiKey::Char('5'),
        KeyCode::Digit6 => UiKey::Char('6'),
        KeyCode::Digit7 => UiKey::Char('7'),
        KeyCode::Digit8 => UiKey::Char('8'),
        KeyCode::Digit9 => UiKey::Char('9'),
        KeyCode::KeyA => UiKey::Char('a'),
        KeyCode::KeyD => UiKey::Char('d'),
        KeyCode::KeyE => UiKey::Char('e'),
        KeyCode::KeyQ => UiKey::Char('q'),
        KeyCode::KeyS => UiKey::Char('s'),
        KeyCode::KeyT => UiKey::Char('t'),
        KeyCode::KeyW => UiKey::Char('w'),
        KeyCode::Other(0x08) => UiKey::Backspace,
        KeyCode::Other(0x2E) => UiKey::Delete,
        KeyCode::Other(0x24) => UiKey::Home,
        KeyCode::Other(0x23) => UiKey::End,
        KeyCode::Other(code) if (b'A' as u32..=b'Z' as u32).contains(&code) => {
            UiKey::Char((code as u8 as char).to_ascii_lowercase())
        }
        _ => return None,
    })
}

/// Translate one widget draw command into packet quads.
///
/// A border is its own quad under the fill: the packet has no border field, and
/// the engine merge sorts by push order, so the fill lands on top unchanged.
/// `PushClip` / `PopClip` / `Line` stay untranslated until a consumer needs them.
fn push_command(out: &mut prism_ui_draw::UiOverlayInput, cmd: &UiDrawCommand, scale: f32) {
    let scale_rect = |r: &Rect| [r.x * scale, r.y * scale, r.w * scale, r.h * scale];
    match cmd {
        UiDrawCommand::Quad {
            rect,
            color,
            border_color,
            border_width,
            radius,
            texture,
            material,
        } => {
            let backdrop_sigma = material
                .as_ref()
                .map_or(0.0, |material| material.backdrop_sigma * scale);
            let texture = texture.map(|t| t.0);
            if *border_width > 0.0 && border_color.a > 0.0 {
                let inset = *border_width * scale;
                let outer = scale_rect(rect);
                if color.a <= 0.001 && texture.is_none() && backdrop_sigma <= 0.0 {
                    let bc = border_color.to_array();
                    let w = outer[2];
                    let h = outer[3];
                    let t = inset.min(w * 0.5).min(h * 0.5);
                    if t > 0.0 {
                        out.push_quad(UiQuad {
                            rect: [outer[0], outer[1], w, t],
                            color: bc,
                            ..Default::default()
                        });
                        out.push_quad(UiQuad {
                            rect: [outer[0], outer[1] + h - t, w, t],
                            color: bc,
                            ..Default::default()
                        });
                        let side_h = (h - t * 2.0).max(0.0);
                        if side_h > 0.0 {
                            out.push_quad(UiQuad {
                                rect: [outer[0], outer[1] + t, t, side_h],
                                color: bc,
                                ..Default::default()
                            });
                            out.push_quad(UiQuad {
                                rect: [outer[0] + w - t, outer[1] + t, t, side_h],
                                color: bc,
                                ..Default::default()
                            });
                        }
                    }
                } else {
                    let inner = [
                        outer[0] + inset,
                        outer[1] + inset,
                        (outer[2] - inset * 2.0).max(0.0),
                        (outer[3] - inset * 2.0).max(0.0),
                    ];
                    out.push_quad(UiQuad {
                        rect: outer,
                        color: border_color.to_array(),
                        border_radius: *radius * scale,
                        texture: None,
                        backdrop_sigma,
                    });
                    out.push_quad(UiQuad {
                        rect: inner,
                        color: color.to_array(),
                        border_radius: (*radius * scale - inset).max(0.0),
                        texture,
                        backdrop_sigma,
                    });
                }
            } else {
                out.push_quad(UiQuad {
                    rect: scale_rect(rect),
                    color: color.to_array(),
                    border_radius: *radius * scale,
                    texture,
                    backdrop_sigma,
                });
            }
        }
        UiDrawCommand::Text {
            rect,
            content,
            font_size,
            color,
            align,
            wrap,
            outline_width,
            outline_color,
            shadow_offset,
            shadow_color,
        } => {
            out.push_text(UiTextInput {
                rect: scale_rect(rect),
                content: content.clone(),
                font_size: *font_size * scale,
                color: color.to_array(),
                alignment: match align {
                    TextAlign::Left => prism_ui_draw::UiTextAlign::Left,
                    TextAlign::Center => prism_ui_draw::UiTextAlign::Center,
                    TextAlign::Right => prism_ui_draw::UiTextAlign::Right,
                },
                font: None,
                wrap: *wrap,
                outline_width: *outline_width * scale,
                outline_color: outline_color.to_array(),
                shadow_offset: [shadow_offset.x * scale, shadow_offset.y * scale],
                shadow_color: shadow_color.to_array(),
            });
        }
        UiDrawCommand::DropShadow {
            rect,
            radius,
            color,
            offset,
            ..
        } => {
            out.push_quad(UiQuad {
                rect: [
                    (rect.x + offset.x) * scale,
                    (rect.y + offset.y) * scale,
                    rect.w * scale,
                    rect.h * scale,
                ],
                color: color.to_array(),
                border_radius: *radius * scale,
                texture: None,
                backdrop_sigma: 0.0,
            });
        }
        UiDrawCommand::Line { a, b, color, width } => {
            if color.a > 0.0 && *width > 0.0 {
                push_line_quads(out, *a, *b, *color, *width, scale);
            }
        }
        UiDrawCommand::PushClip(_) | UiDrawCommand::PopClip => {}
    }
}

fn push_line_quads(
    out: &mut prism_ui_draw::UiOverlayInput,
    a: glam::Vec2,
    b: glam::Vec2,
    color: prism_ui::prelude::Color,
    width: f32,
    scale: f32,
) {
    let w = (width * scale).max(1.0);
    let half = w * 0.5;
    let p0 = a * scale;
    let p1 = b * scale;
    let c = color.to_array();

    if (p0.y - p1.y).abs() < 0.05 {
        let min_x = p0.x.min(p1.x);
        let len = (p1.x - p0.x).abs().max(w);
        out.push_quad(UiQuad {
            rect: [min_x, p0.y - half, len, w],
            color: c,
            border_radius: half,
            ..Default::default()
        });
        return;
    }
    if (p0.x - p1.x).abs() < 0.05 {
        let min_y = p0.y.min(p1.y);
        let len = (p1.y - p0.y).abs().max(w);
        out.push_quad(UiQuad {
            rect: [p0.x - half, min_y, w, len],
            color: c,
            border_radius: half,
            ..Default::default()
        });
        return;
    }

    let delta = p1 - p0;
    let dist = delta.length();
    let step = (w * 0.45).max(1.25);
    let steps = (dist / step).ceil().clamp(1.0, 256.0) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let pt = p0 + delta * t;
        out.push_quad(UiQuad {
            rect: [pt.x - half, pt.y - half, w, w],
            color: c,
            border_radius: half,
            ..Default::default()
        });
    }
}

/// Flatten the widget draw list into physical-pixel overlay commands scaled by `ui_scale`.
pub fn to_ui_overlay_scaled(src: &UiDrawList, ui_scale: f32) -> prism_ui_draw::UiOverlayInput {
    let s = if ui_scale.is_finite() && ui_scale > 0.0 {
        ui_scale
    } else {
        1.0
    };
    let mut out = prism_ui_draw::UiOverlayInput::default();
    for cmd in &src.commands {
        push_command(&mut out, cmd, s);
    }
    out
}

/// Flatten the widget draw list into the packet the engine merges and the
/// renderer rasterizes.
pub fn to_ui_overlay(src: &UiDrawList) -> prism_ui_draw::UiOverlayInput {
    to_ui_overlay_scaled(src, 1.0)
}

/// The layer every editor chrome command lands on: the engine merges
/// externals into this same layer, so both channels sort together and the
/// packet's interleaved quad/text sequence survives.
const EDITOR_LAYER: i32 = prism_engine::ui::EXTERNAL_LAYER;

/// Hand the editor draw packet to the engine.
///
/// The engine rebuilds `UiDrawList` in `ui::render` from ECS UI entities, and the
/// editor system runs before it, so the merge in `merge_external_quads` keeps both:
/// engine commands stay in their layers, editor commands go on top in
/// `EDITOR_LAYER` so editor chrome cannot be drawn under a scene UI.
///
/// Quads ride the `ExternalUiQuads` channel; text has no external channel and
/// joins the engine's own draw list directly. Both carry a shared increasing
/// `order` within `EDITOR_LAYER`, so replaying `packet.order` reproduces the
/// widget tree's exact quad/text sequence — a scrim still covers earlier text.
pub fn submit_draw_list(world: &mut World, src: &UiDrawList) {
    submit_draw_list_scaled(world, src, resolve_ui_scale(world, None));
}

/// Hand the editor draw packet to the engine scaled by `ui_scale` into physical pixels.
pub fn submit_draw_list_scaled(world: &mut World, src: &UiDrawList, ui_scale: f32) {
    let packet = to_ui_overlay_scaled(src, ui_scale);
    submit_overlay_packet(world, &packet);
}

/// Submit a pre-built, already-scaled [`prism_ui_draw::UiOverlayInput`] into `World`.
pub fn submit_overlay_packet(world: &mut World, packet: &prism_ui_draw::UiOverlayInput) {
    let mut engine_list = world
        .remove_resource::<prism_engine::ui::UiDrawList>()
        .unwrap_or_default();
    for (idx, cmd) in packet.order.iter().enumerate() {
        let order = idx as u32;
        match cmd {
            prism_ui_draw::UiOverlayDraw::Quad(index) => {
                if let Some(quad) = packet.quads.get(*index as usize) {
                    engine_list.push_quad(prism_engine::ui::UiQuad {
                        rect: quad.rect,
                        color: quad.color,
                        border_radius: quad.border_radius,
                        texture: quad.texture,
                        backdrop_sigma: quad.backdrop_sigma,
                        layer: EDITOR_LAYER,
                        order,
                    });
                }
            }
            prism_ui_draw::UiOverlayDraw::Text(index) => {
                if let Some(text) = packet.texts.get(*index as usize) {
                    engine_list.push_text(prism_engine::ui::UiTextCmd {
                        rect: text.rect,
                        content: text.content.clone(),
                        font_size: text.font_size,
                        color: text.color,
                        alignment: match text.alignment {
                            prism_ui_draw::UiTextAlign::Left => {
                                prism_engine::ui::components::TextAlign::Left
                            }
                            prism_ui_draw::UiTextAlign::Center => {
                                prism_engine::ui::components::TextAlign::Center
                            }
                            prism_ui_draw::UiTextAlign::Right => {
                                prism_engine::ui::components::TextAlign::Right
                            }
                        },
                        font: String::new(),
                        wrap: text.wrap,
                        outline_width: text.outline_width,
                        outline_color: text.outline_color,
                        shadow_offset: text.shadow_offset,
                        shadow_color: text.shadow_color,
                        layer: EDITOR_LAYER,
                        order,
                    });
                }
            }
        }
    }
    world.insert_resource(engine_list);
}

/// Publish the desired mouse cursor icon into the engine [`World`].
pub fn submit_cursor(world: &mut World, cursor: CursorHint) {
    use prism_engine::ui::{DesiredUiCursor, UiCursorIcon};
    let mapped = match cursor {
        CursorHint::Default => UiCursorIcon::Default,
        CursorHint::Pointer => UiCursorIcon::Pointer,
        CursorHint::Text => UiCursorIcon::Text,
        CursorHint::ResizeHorizontal => UiCursorIcon::ResizeHorizontal,
        CursorHint::ResizeVertical => UiCursorIcon::ResizeVertical,
        CursorHint::ResizeNwSe => UiCursorIcon::ResizeNwSe,
        CursorHint::ResizeNeSw => UiCursorIcon::ResizeNeSw,
        CursorHint::Grab => UiCursorIcon::Grab,
        CursorHint::Grabbing => UiCursorIcon::Grabbing,
    };
    world.insert_resource(DesiredUiCursor(mapped));
}

/// Signal the host application loop to exit cleanly.
pub fn request_exit(world: &mut World) {
    world.insert_resource(prism_engine::ui::ExitRequested);
}
