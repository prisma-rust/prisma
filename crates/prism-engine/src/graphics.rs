//! Immediate-mode `Graphics` draw API and SRP `RenderGraph` re-exports.
//!
//! Call [`Graphics::draw_mesh`] or [`Graphics::draw_mesh_with_state`] during simulation/update
//! to submit meshes directly without spawning ECS entities; [`render_system`](crate::render_system)
//! drains the queue into the frame's draw list before sorting and culling.

use prism_ecs::World;
use prism_render::managers::MeshHandle;
pub use prism_render::render_graph::{
    DrawItem, DrawState, GraphResources, PassInfo, PassKind, RenderContext, RenderGraph,
    RenderPassNode, ResourceHandle, FORWARD_ALBEDO_H, FORWARD_COLOR_H, FORWARD_DEPTH_H,
    FORWARD_NORMAL_H, FORWARD_VELOCITY_H,
};
pub use prism_render::{ComputeShaderPass, CustomPassPush, FullscreenShaderPass, ShaderHandle};

/// Per-world queue of immediate-mode draw calls submitted via [`Graphics`].
#[derive(Default)]
pub struct ImmediateDrawQueue {
    items: Vec<DrawItem>,
}

/// GL / Unity-`Graphics`-style immediate draw entry points.
pub struct Graphics;

impl Graphics {
    /// Submit a mesh draw for the current frame using default [`DrawState`].
    pub fn draw_mesh(
        world: &mut World,
        mesh: MeshHandle,
        model: [[f32; 4]; 4],
        material: Option<u32>,
        shader: Option<ShaderHandle>,
    ) {
        Self::draw_mesh_with_state(world, mesh, model, material, shader, DrawState::default());
    }

    /// Submit a mesh draw for the current frame with explicit [`DrawState`].
    pub fn draw_mesh_with_state(
        world: &mut World,
        mesh: MeshHandle,
        model: [[f32; 4]; 4],
        material: Option<u32>,
        shader: Option<ShaderHandle>,
        state: DrawState,
    ) {
        Self::draw_item(
            world,
            DrawItem {
                mesh,
                entity_id: u32::MAX,
                model,
                material,
                cast_shadow: true,
                visible_in_main_pass: true,
                cast_shadow_two_sided: false,
                state,
                world_bounds: None,
                index_start: 0,
                index_count: None,
                bone_offset: None,
                splat_slots: [u32::MAX; 4],
                splat_tiling: 0.0,
                shader,
            },
        );
    }

    /// Submit a raw [`DrawItem`] for the current frame.
    pub fn draw_item(world: &mut World, item: DrawItem) {
        if let Some(queue) = world.get_resource_mut::<ImmediateDrawQueue>() {
            queue.items.push(item);
        } else {
            world.insert_resource(ImmediateDrawQueue { items: vec![item] });
        }
    }

    /// Drain all queued immediate draw items into `out`.
    pub fn drain_into(world: &mut World, out: &mut Vec<DrawItem>) {
        if let Some(queue) = world.get_resource_mut::<ImmediateDrawQueue>() {
            out.append(&mut queue.items);
        }
    }
}
