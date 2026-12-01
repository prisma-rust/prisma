//! `RenderMaterialManager` — PBR material slot pool with a per-FIF device
//! SSBO.
//!
//! Each [`MaterialData`] the engine hands in gets a stable slot index in
//! the material SSBO. The slot is what the shader uses to look up the
//! material parameters; the material handle itself is just CPU-side
//! identity used by the engine to translate asset material handles
//! into a render-side handle.
//!
//! ## Layout
//!
//! `GpuMaterial` is a `#[repr(C)]` POD struct the shader mirrors exactly.
//! The total size and field offsets are pinned by a compile-time assertion
//! so changes to the Rust struct also require updating the shader (and
//! vice versa).
//!
//! ## Synchronization
//!
//! P0: one material SSBO updated synchronously when `upload` is called.
//! No double-buffering — the renderer is expected to call `upload` after
//! all material mutations for a frame are done, before the frame's
//! `cmd_draw_indexed` calls start. A future pass splits the storage into
//! a per-FIF pair to overlap CPU upload with GPU consumption.

use anyhow::Context as _;
use ash::vk;
use ash::vk::Handle as _;
use slotmap::{new_key_type, SlotMap};

use crate::buffer::{self, BufferUsage, MemoryProperties};
use crate::context::VulkanContext;

/// Maximum number of materials. Caps the SSBO size at 1024 entries; beyond
/// that the renderer logs a warning and stops allocating new slots. The
/// number is deliberately small in P0 — a real production engine would
/// size this from a config setting.
pub const MATERIAL_SSBO_MAX: u32 = 1024;

new_key_type! {
    /// Slotmap handle into [`RenderMaterialManager`].
    pub struct MaterialHandle;
}

/// How a material's base-colour alpha affects visibility.
///
/// Render-side mirror of the cooked `prism_asset::formats::MaterialAlphaMode`;
/// `prism-render` deliberately does not depend on the asset crate, and the
/// engine maps one to the other while building upload inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaterialAlphaMode {
    /// Alpha is ignored for visibility: geometry can use the AS `OPAQUE` flag.
    Opaque,
    /// Alpha is tested against a cutoff; empty-space fragments are holes.
    #[default]
    Mask,
    /// Alpha blends; triangles must stay non-opaque in ray queries.
    Blend,
}

impl MaterialAlphaMode {
    /// True when visibility never depends on the sampled alpha value.
    pub fn is_opaque(self) -> bool {
        matches!(self, Self::Opaque)
    }

    /// Encoding used by the shader (`GpuMaterial.alpha_mode`): 0/1/2.
    pub fn as_shader_u32(self) -> u32 {
        match self {
            Self::Opaque => 0,
            Self::Mask => 1,
            Self::Blend => 2,
        }
    }
}

/// Alpha cutoff used when a material carries none (glTF default).
pub const DEFAULT_ALPHA_CUTOFF: f32 = 0.5;

/// Shader-visible material record, laid out by the Slang `GpuMaterial`
/// reflection in `scene_frag.slang`.
///
/// `base_color` is linear; bindless SRV slots use `u32::MAX` for "no texture",
/// so the shader falls back to the scalar fields.
pub use crate::shader_bindings::scene_frag::GpuMaterial;

/// Custom shader parameter block per material slot (`set 0, binding 5`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuCustomMaterial {
    pub params: [[f32; 4]; 8],
}

/// Plain-data material description used at the manager boundary. The
/// engine layer translates `prism_asset::MaterialData` into this; the
/// four optional texture slots carry the render-side bindless SRV slot
/// (or `u32::MAX` for "no texture").
#[derive(Debug, Clone)]
pub struct MaterialUploadInput {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub albedo_tex: Option<u32>,
    pub normal_tex: Option<u32>,
    pub metallic_roughness_tex: Option<u32>,
    pub emissive_tex: Option<u32>,
    pub occlusion_tex: Option<u32>,
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    pub transmission: f32,
    pub ior: f32,
    pub translucency: f32,
    pub anisotropy: f32,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub emissive_strength: f32,
    /// How base-colour alpha affects visibility. `Opaque` materials may use the
    /// acceleration-structure `OPAQUE` flag, which removes the per-candidate
    /// alpha test from ray traversal.
    pub alpha_mode: MaterialAlphaMode,
    /// Alpha test threshold for `Mask` materials.
    pub alpha_cutoff: f32,
}

impl Default for MaterialUploadInput {
    fn default() -> Self {
        Self {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0; 3],
            albedo_tex: None,
            normal_tex: None,
            metallic_roughness_tex: None,
            emissive_tex: None,
            occlusion_tex: None,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            transmission: 0.0,
            ior: 1.5,
            translucency: 0.0,
            anisotropy: 0.0,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            emissive_strength: 1.0,
            alpha_mode: MaterialAlphaMode::Mask,
            alpha_cutoff: DEFAULT_ALPHA_CUTOFF,
        }
    }
}

impl MaterialUploadInput {
    /// True when this material's geometry can be marked opaque in an AS: its
    /// visibility never depends on the sampled alpha value.
    pub fn is_opaque(&self) -> bool {
        self.alpha_mode.is_opaque()
    }

    /// Pack scalar parameters into a [`GpuMaterial`]. The texture
    /// indices are left at `u32::MAX` when `None`.
    pub fn to_gpu(&self) -> GpuMaterial {
        GpuMaterial {
            base_color: self.base_color,
            metallic_roughness_emissive: [
                self.metallic,
                self.roughness,
                self.emissive[0],
                self.emissive_strength,
            ],
            albedo_idx: self.albedo_tex.unwrap_or(u32::MAX),
            normal_idx: self.normal_tex.unwrap_or(u32::MAX),
            metallic_roughness_idx: self.metallic_roughness_tex.unwrap_or(u32::MAX),
            emissive_idx: self.emissive_tex.unwrap_or(u32::MAX),
            transmission_factor: [
                self.transmission,
                self.ior,
                self.translucency,
                self.anisotropy,
            ],
            clearcoat: [self.clearcoat, self.clearcoat_roughness, 0.0, 0.0],
            transmission_tex_idx: u32::MAX,
            occlusion_idx: self.occlusion_tex.unwrap_or(u32::MAX),
            normal_scale: self.normal_scale,
            occlusion_strength: self.occlusion_strength,
            alpha_cutoff: self.alpha_cutoff,
            alpha_mode: self.alpha_mode.as_shader_u32(),
            alpha_pad: [0.0; 2],
        }
    }
}

/// Manager of GPU materials. Holds a slot pool + a single device-local
/// storage buffer that the material SSBO descriptor references.
pub struct RenderMaterialManager {
    /// Slotmap-typed CPU handles; index in this map is *not* the SSBO
    /// slot — use `slot_of()` to translate.
    materials: SlotMap<MaterialHandle, MaterialUploadInput>,
    /// Reverse index from SSBO slot → material handle. `slots[slot]`
    /// is the handle currently occupying that slot, or `None` if free.
    slots: Vec<Option<MaterialHandle>>,
    /// Free-list of SSBO slot indices.
    free_list: Vec<u32>,
    /// The material SSBO (device-local, STORAGE_BUFFER usage). Sized to
    /// `MATERIAL_SSBO_MAX * size_of::<GpuMaterial>()`.
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    /// Cached view of the SSBO contents, indexed by slot. Uploaded into
    /// `buffer` when `upload` is called.
    gpu_data: Vec<GpuMaterial>,
    custom_buffer: vk::Buffer,
    custom_memory: vk::DeviceMemory,
    custom_gpu_data: Vec<GpuCustomMaterial>,
    /// Dirty bits: `dirty_slots[slot] = true` means the GPU data at
    /// this slot needs to be re-uploaded.
    dirty_slots: Vec<bool>,
    destroyed: bool,
}

impl RenderMaterialManager {
    /// Allocate the material SSBO. The buffer is initialized to zero
    /// (all slots invalid until populated).
    pub fn new(context: &VulkanContext) -> anyhow::Result<Self> {
        let slot_size = std::mem::size_of::<GpuMaterial>() as vk::DeviceSize;
        let total = slot_size * (MATERIAL_SSBO_MAX as vk::DeviceSize);

        let (buffer, memory) = buffer::create_buffer(
            context,
            total,
            BufferUsage::STORAGE_BUFFER | BufferUsage::TRANSFER_DST,
            MemoryProperties::DEVICE_LOCAL,
        )
        .context("RenderMaterialManager::new: create SSBO")?;

        let custom_total = (std::mem::size_of::<GpuCustomMaterial>() as vk::DeviceSize)
            * (MATERIAL_SSBO_MAX as vk::DeviceSize);
        let (custom_buffer, custom_memory) = buffer::create_buffer(
            context,
            custom_total,
            BufferUsage::STORAGE_BUFFER | BufferUsage::TRANSFER_DST,
            MemoryProperties::DEVICE_LOCAL,
        )
        .context("RenderMaterialManager::new: create custom SSBO")?;

        let gpu_data = vec![
            GpuMaterial {
                base_color: [0.0; 4],
                metallic_roughness_emissive: [0.0; 4],
                albedo_idx: u32::MAX,
                normal_idx: u32::MAX,
                metallic_roughness_idx: u32::MAX,
                emissive_idx: u32::MAX,
                transmission_factor: [0.0; 4],
                clearcoat: [0.0; 4],
                transmission_tex_idx: u32::MAX,
                occlusion_idx: u32::MAX,
                normal_scale: 1.0,
                occlusion_strength: 1.0,
                alpha_cutoff: DEFAULT_ALPHA_CUTOFF,
                alpha_mode: MaterialAlphaMode::Mask.as_shader_u32(),
                alpha_pad: [0.0; 2],
            };
            MATERIAL_SSBO_MAX as usize
        ];
        let dirty_slots = vec![true; MATERIAL_SSBO_MAX as usize];
        let free_list: Vec<u32> = (0..MATERIAL_SSBO_MAX).rev().collect();

        Ok(Self {
            materials: SlotMap::with_key(),
            slots: vec![None; MATERIAL_SSBO_MAX as usize],
            free_list,
            buffer,
            memory,
            gpu_data,
            custom_buffer,
            custom_memory,
            custom_gpu_data: vec![GpuCustomMaterial::default(); MATERIAL_SSBO_MAX as usize],
            dirty_slots,
            destroyed: false,
        })
    }

    /// Register a new material and return its handle. The slot is taken
    /// from the free list; if the pool is exhausted, an error is returned
    /// and the handle is not assigned.
    pub fn register(&mut self, data: MaterialUploadInput) -> anyhow::Result<MaterialHandle> {
        let slot = self
            .free_list
            .pop()
            .ok_or_else(|| anyhow::anyhow!("RenderMaterialManager: pool exhausted"))?;
        self.gpu_data[slot as usize] = data.to_gpu();
        self.dirty_slots[slot as usize] = true;
        let handle = self.materials.insert(data);
        self.slots[slot as usize] = Some(handle);
        Ok(handle)
    }

    /// Update an existing material in place. Marks its slot dirty so the
    /// next `upload` re-writes the SSBO.
    pub fn update(
        &mut self,
        handle: MaterialHandle,
        data: MaterialUploadInput,
    ) -> anyhow::Result<()> {
        let slot = self.slot_of(handle).ok_or_else(|| {
            anyhow::anyhow!("RenderMaterialManager::update: unknown handle {handle:?}")
        })?;
        self.gpu_data[slot as usize] = data.to_gpu();
        self.dirty_slots[slot as usize] = true;
        self.materials[handle] = data;
        Ok(())
    }

    /// Translate a CPU handle to its SSBO slot. Returns `None` if the
    /// handle is unknown (it has been removed, or was never registered).
    pub fn slot_of(&self, handle: MaterialHandle) -> Option<u32> {
        self.slots
            .iter()
            .position(|h| *h == Some(handle))
            .map(|i| i as u32)
    }

    /// Alpha semantics of the material in an SSBO slot. `None` when the slot is
    /// free or the handle is unknown.
    pub fn alpha_mode_of_slot(&self, slot: u32) -> Option<MaterialAlphaMode> {
        let handle = (*self.slots.get(slot as usize)?)?;
        self.materials.get(handle).map(|data| data.alpha_mode)
    }

    /// Whether the material in an SSBO slot may use the AS `OPAQUE` flag.
    pub fn is_opaque_slot(&self, slot: u32) -> bool {
        self.alpha_mode_of_slot(slot)
            .is_some_and(MaterialAlphaMode::is_opaque)
    }

    /// Underlying Vulkan buffer. The descriptor set the renderer builds
    /// references this buffer at `materials_binding`.
    pub fn buffer(&self) -> vk::Buffer {
        self.buffer
    }

    /// Underlying custom material parameters SSBO (`set 0, binding 5`).
    pub fn custom_buffer(&self) -> vk::Buffer {
        self.custom_buffer
    }

    /// Update custom shader parameters (`[[vk::binding(5, 0)]]`) for an existing material.
    pub fn set_custom_params(
        &mut self,
        handle: MaterialHandle,
        custom: GpuCustomMaterial,
    ) -> anyhow::Result<()> {
        let slot = self.slot_of(handle).ok_or_else(|| {
            anyhow::anyhow!("RenderMaterialManager::set_custom_params: unknown handle {handle:?}")
        })?;
        self.custom_gpu_data[slot as usize] = custom;
        self.dirty_slots[slot as usize] = true;
        Ok(())
    }

    /// Uploads all dirty slots to the device. P0 implementation uploads
    /// the entire SSBO (cheap because the buffer is small — 1024 * 48B =
    /// 48KB). A future pass uploads only the dirty range and keeps a
    /// per-FIF pair.
    pub fn upload(
        &mut self,
        context: &VulkanContext,
        command_pool: vk::CommandPool,
        graphics_queue: vk::Queue,
    ) -> anyhow::Result<()> {
        let total_size = self.gpu_data.len() * std::mem::size_of::<GpuMaterial>();
        let bytes: &[u8] = bytemuck::cast_slice(&self.gpu_data);
        unsafe {
            buffer::upload_to_buffer(
                context,
                command_pool,
                graphics_queue,
                self.buffer,
                total_size as vk::DeviceSize,
                bytes,
            )
        }
        .context("RenderMaterialManager::upload")?;
        let custom_size = self.custom_gpu_data.len() * std::mem::size_of::<GpuCustomMaterial>();
        let custom_bytes: &[u8] = bytemuck::cast_slice(&self.custom_gpu_data);
        unsafe {
            buffer::upload_to_buffer(
                context,
                command_pool,
                graphics_queue,
                self.custom_buffer,
                custom_size as vk::DeviceSize,
                custom_bytes,
            )
        }
        .context("RenderMaterialManager::upload custom")?;
        for d in self.dirty_slots.iter_mut() {
            *d = false;
        }
        Ok(())
    }

    /// Release a material slot back to the free list.
    pub fn unregister(&mut self, handle: MaterialHandle) {
        if let Some(slot) = self.slot_of(handle) {
            self.gpu_data[slot as usize] = GpuMaterial {
                base_color: [0.0; 4],
                metallic_roughness_emissive: [0.0; 4],
                albedo_idx: u32::MAX,
                normal_idx: u32::MAX,
                metallic_roughness_idx: u32::MAX,
                emissive_idx: u32::MAX,
                transmission_factor: [0.0; 4],
                clearcoat: [0.0; 4],
                transmission_tex_idx: u32::MAX,
                occlusion_idx: u32::MAX,
                normal_scale: 1.0,
                occlusion_strength: 1.0,
                alpha_cutoff: DEFAULT_ALPHA_CUTOFF,
                alpha_mode: MaterialAlphaMode::Mask.as_shader_u32(),
                alpha_pad: [0.0; 2],
            };
            self.custom_gpu_data[slot as usize] = GpuCustomMaterial::default();
            self.dirty_slots[slot as usize] = true;
            self.slots[slot as usize] = None;
            self.free_list.push(slot);
        }
        self.materials.remove(handle);
    }

    /// Release by **SSBO slot bit** (#495 hot reload / entity destroy).
    ///
    /// Component stores `MaterialRef.material_slot`, not renderer handle, so this inside
    /// uses incorrect slot bit to look up handle again via `unregister` (copy GPU data + return empty idle table).
    pub fn unregister_slot(&mut self, slot: u32) -> bool {
        let Some(handle) = self.slots.get(slot as usize).copied().flatten() else {
            return false;
        };
        self.unregister(handle);
        true
    }

    /// Release every material. Idempotent.
    pub fn destroy(&mut self, device: &ash::Device) {
        for (_, _) in self.materials.drain() {}
        self.slots.iter_mut().for_each(|s| *s = None);
        self.free_list = (0..MATERIAL_SSBO_MAX).rev().collect();
        if !self.buffer.is_null() {
            unsafe { device.destroy_buffer(self.buffer, None) };
            self.buffer = vk::Buffer::null();
        }
        if !self.memory.is_null() {
            unsafe { device.free_memory(self.memory, None) };
            self.memory = vk::DeviceMemory::null();
        }
        if !self.custom_buffer.is_null() {
            unsafe { device.destroy_buffer(self.custom_buffer, None) };
            self.custom_buffer = vk::Buffer::null();
        }
        if !self.custom_memory.is_null() {
            unsafe { device.free_memory(self.custom_memory, None) };
            self.custom_memory = vk::DeviceMemory::null();
        }
        self.destroyed = true;
    }

    pub fn len(&self) -> usize {
        self.materials.len()
    }

    /// Debug helper: the GPU mirror of one SSBO slot, if populated.
    pub fn debug_slot(&self, slot: u32) -> Option<GpuMaterial> {
        self.gpu_data.get(slot as usize).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.materials.is_empty()
    }

    /// Resident material slot count and estimated byte count (#518 Phase 2).
    pub fn stats(&self) -> (usize, u64) {
        let count = self.materials.len();
        (
            count,
            count as u64 * std::mem::size_of::<GpuMaterial>() as u64,
        )
    }
}

impl Drop for RenderMaterialManager {
    fn drop(&mut self) {
        debug_assert!(
            self.destroyed || self.materials.is_empty(),
            "RenderMaterialManager dropped without explicit destroy()"
        );
    }
}

#[cfg(test)]
#[path = "material_manager_tests.rs"]
mod tests;
