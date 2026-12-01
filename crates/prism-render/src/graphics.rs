//! SRP-style custom render passes and immediate-draw helpers (`FullscreenShaderPass`,
//! `ComputeShaderPass`).

use anyhow::{Context as _, Result};
use ash::vk;

use crate::compute::ComputePipeline;
use crate::pipeline::{GraphicsPipeline, PipelineDesc};
use crate::render_graph::{
    PassInfo, PassKind, RenderContext, RenderGraphBuilder, RenderPassNode, RenderSettings,
    ResourceHandle, ResourceUsage, FORWARD_COLOR_H,
};
use crate::shader;

/// Push-constant payload shared by [`FullscreenShaderPass`] and [`ComputeShaderPass`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CustomPassPush {
    pub params: [[f32; 4]; 4],
}

/// Ready-to-use SRP fullscreen fragment pass inserted into [`crate::render_graph::RenderGraph`].
///
/// Binds:
/// - `set 0, binding 0`: `Sampler2D` input color (defaults to `FORWARD_COLOR_H`)
/// - `set 0, binding 1`: `ConstantBuffer<FrameUBO>` (`time`, `deltaTime`, `viewportW`, `viewportH`, ...)
/// - `push_constant` (64 bytes, `FRAGMENT`): [`CustomPassPush`] (`params[0..4]`)
///
/// Renders into an internal `R16G16B16A16_SFLOAT` image and copies the result back into `target_handle`
/// so multiple fullscreen passes can be chained before `PostPass` tonemapping.
pub struct FullscreenShaderPass {
    name: String,
    frag_spv: Vec<u8>,
    input_handle: ResourceHandle,
    target_handle: ResourceHandle,
    pub push: CustomPassPush,
    pub enabled: bool,
    device: Option<ash::Device>,
    sampler: Option<vk::Sampler>,
    set_layout: Option<vk::DescriptorSetLayout>,
    pool: Option<vk::DescriptorPool>,
    set: Option<vk::DescriptorSet>,
    render_pass: Option<vk::RenderPass>,
    pipeline: Option<GraphicsPipeline>,
    scratch_image: Option<vk::Image>,
    scratch_memory: Option<vk::DeviceMemory>,
    scratch_view: Option<vk::ImageView>,
    framebuffer: Option<vk::Framebuffer>,
    scratch_extent: vk::Extent2D,
}

impl FullscreenShaderPass {
    /// Create a fullscreen pass from fragment SPIR-V bytecode targeting `FORWARD_COLOR_H`.
    pub fn new(name: impl Into<String>, frag_spv: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            frag_spv,
            input_handle: FORWARD_COLOR_H,
            target_handle: FORWARD_COLOR_H,
            push: CustomPassPush::default(),
            enabled: true,
            device: None,
            sampler: None,
            set_layout: None,
            pool: None,
            set: None,
            render_pass: None,
            pipeline: None,
            scratch_image: None,
            scratch_memory: None,
            scratch_view: None,
            framebuffer: None,
            scratch_extent: vk::Extent2D {
                width: 0,
                height: 0,
            },
        }
    }

    /// Replace the fragment SPIR-V bytecode at runtime (rebuilds pipeline on next frame).
    pub fn set_shader_spv(&mut self, frag_spv: Vec<u8>) {
        self.frag_spv = frag_spv;
        self.pipeline = None;
    }

    fn destroy_scratch(&mut self) {
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if let Some(fb) = self.framebuffer.take() {
            unsafe { device.destroy_framebuffer(fb, None) };
        }
        if let Some(view) = self.scratch_view.take() {
            unsafe { device.destroy_image_view(view, None) };
        }
        if let Some(img) = self.scratch_image.take() {
            unsafe { device.destroy_image(img, None) };
        }
        if let Some(mem) = self.scratch_memory.take() {
            unsafe { device.free_memory(mem, None) };
        }
    }

    fn ensure_resources(&mut self, ctx: &RenderContext) -> Result<()> {
        let device = ctx.device;
        if self.device.is_none() {
            self.device = Some(device.clone());
        }
        if self.sampler.is_none() {
            let sampler = unsafe {
                device.create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::LINEAR)
                        .min_filter(vk::Filter::LINEAR)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                    None,
                )
            }
            .context("FullscreenShaderPass: create sampler")?;
            self.sampler = Some(sampler);
        }
        if self.set_layout.is_none() {
            let bindings = [
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(1)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            ];
            let layout = unsafe {
                device.create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
            }
            .context("FullscreenShaderPass: create descriptor layout")?;
            self.set_layout = Some(layout);
        }
        if self.pool.is_none() {
            let pool_sizes = [
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                    descriptor_count: 1,
                },
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::UNIFORM_BUFFER,
                    descriptor_count: 1,
                },
            ];
            let pool = unsafe {
                device.create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1)
                        .pool_sizes(&pool_sizes),
                    None,
                )
            }
            .context("FullscreenShaderPass: create descriptor pool")?;
            let layout = self.set_layout.expect("layout created above");
            let sets = unsafe {
                device.allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(pool)
                        .set_layouts(std::slice::from_ref(&layout)),
                )
            }
            .context("FullscreenShaderPass: allocate descriptor set")?;
            self.pool = Some(pool);
            self.set = Some(sets[0]);
        }
        if self.render_pass.is_none() {
            let color_att = vk::AttachmentDescription::default()
                .format(vk::Format::R16G16B16A16_SFLOAT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
            let color_ref = vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            let subpass = vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(std::slice::from_ref(&color_ref));
            let rp = unsafe {
                device.create_render_pass(
                    &vk::RenderPassCreateInfo::default()
                        .attachments(std::slice::from_ref(&color_att))
                        .subpasses(std::slice::from_ref(&subpass)),
                    None,
                )
            }
            .context("FullscreenShaderPass: create render pass")?;
            self.render_pass = Some(rp);
        }
        if self.pipeline.is_none() {
            let rp = self.render_pass.expect("render pass created above");
            let layout = self.set_layout.expect("layout created above");
            let vert = shader::load_shader_module(device, prism_render_shaders::POST_VERT_SPV)
                .context("FullscreenShaderPass: load post.vert")?;
            let frag = shader::load_shader_module(device, &self.frag_spv)
                .context("FullscreenShaderPass: load fragment shader")?;
            let vert_entry = std::ffi::CString::new("vertexMain").unwrap();
            let frag_entry = std::ffi::CString::new("fragmentMain").unwrap();
            let stages = [
                shader::shader_stage(vk::ShaderStageFlags::VERTEX, vert, &vert_entry),
                shader::shader_stage(vk::ShaderStageFlags::FRAGMENT, frag, &frag_entry),
            ];
            let push = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .offset(0)
                .size(std::mem::size_of::<CustomPassPush>() as u32)];
            let pipeline = GraphicsPipeline::new(&PipelineDesc {
                device,
                shader_stages: &stages,
                vertex_binding_desc: &[],
                vertex_attr_descs: &[],
                descriptor_set_layouts: std::slice::from_ref(&layout),
                push_constant_ranges: &push,
                render_pass: rp,
                subpass: 0,
                cull_mode: Some(vk::CullModeFlags::NONE),
                depth_bias_enable: None,
                depth_bias_constant_factor: None,
                depth_bias_slope_factor: None,
                depth_write_enable: Some(false),
                depth_test_enable: Some(false),
                color_attachment_count: Some(1),
                color_blend_attachments: None,
                front_face: None,
                polygon_mode: None,
            })
            .context("FullscreenShaderPass: create graphics pipeline")?;
            unsafe {
                device.destroy_shader_module(vert, None);
                device.destroy_shader_module(frag, None);
            }
            self.pipeline = Some(pipeline);
        }
        if self.scratch_extent != ctx.extent || self.framebuffer.is_none() {
            self.destroy_scratch();
            let width = ctx.extent.width.max(1);
            let height = ctx.extent.height.max(1);
            let image_info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R16G16B16A16_SFLOAT)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let image = unsafe { device.create_image(&image_info, None) }
                .context("FullscreenShaderPass: create scratch image")?;
            let reqs = unsafe { device.get_image_memory_requirements(image) };
            let mem_props = unsafe {
                ctx.context
                    .instance
                    .get_physical_device_memory_properties(ctx.context.physical_device)
            };
            let mem_type = crate::render_pass::find_memory_type(
                &mem_props,
                reqs.memory_type_bits,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .context("FullscreenShaderPass: find device-local memory")?;
            let memory = unsafe {
                device.allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(reqs.size)
                        .memory_type_index(mem_type),
                    None,
                )
            }
            .context("FullscreenShaderPass: allocate scratch memory")?;
            unsafe { device.bind_image_memory(image, memory, 0) }
                .context("FullscreenShaderPass: bind scratch memory")?;
            let view = unsafe {
                device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(vk::Format::R16G16B16A16_SFLOAT)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
            }
            .context("FullscreenShaderPass: create scratch view")?;
            let rp = self.render_pass.expect("render pass created above");
            let fb = unsafe {
                device.create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(rp)
                        .attachments(std::slice::from_ref(&view))
                        .width(width)
                        .height(height)
                        .layers(1),
                    None,
                )
            }
            .context("FullscreenShaderPass: create framebuffer")?;
            self.scratch_image = Some(image);
            self.scratch_memory = Some(memory);
            self.scratch_view = Some(view);
            self.framebuffer = Some(fb);
            self.scratch_extent = ctx.extent;
        }
        Ok(())
    }
}

impl Drop for FullscreenShaderPass {
    fn drop(&mut self) {
        self.destroy_scratch();
        self.pipeline = None;
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if let Some(rp) = self.render_pass.take() {
            unsafe { device.destroy_render_pass(rp, None) };
        }
        if let Some(pool) = self.pool.take() {
            unsafe { device.destroy_descriptor_pool(pool, None) };
        }
        if let Some(layout) = self.set_layout.take() {
            unsafe { device.destroy_descriptor_set_layout(layout, None) };
        }
        if let Some(sampler) = self.sampler.take() {
            unsafe { device.destroy_sampler(sampler, None) };
        }
    }
}

impl RenderPassNode for FullscreenShaderPass {
    fn name(&self) -> &str {
        &self.name
    }

    fn setup(&mut self, graph: &mut RenderGraphBuilder, _settings: &RenderSettings) {
        graph.read_usage(ResourceUsage {
            handle: self.input_handle,
            access: vk::AccessFlags::SHADER_READ,
            layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            stage: vk::PipelineStageFlags::FRAGMENT_SHADER,
        });
        graph.write_usage(ResourceUsage {
            handle: self.target_handle,
            access: vk::AccessFlags::TRANSFER_WRITE,
            layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            stage: vk::PipelineStageFlags::TRANSFER,
        });
    }

    fn execute(
        &mut self,
        ctx: &RenderContext,
        resources: &mut crate::render_graph::GraphResources,
    ) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let Some(in_view) = resources.published_view(self.input_handle) else {
            return Ok(());
        };
        let Some(target_image) = resources.published_image(self.target_handle) else {
            return Ok(());
        };
        self.ensure_resources(ctx)?;

        let device = ctx.device;
        let set = self.set.expect("set allocated");
        let sampler = self.sampler.expect("sampler created");
        let img_info = vk::DescriptorImageInfo::default()
            .sampler(sampler)
            .image_view(in_view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        let ubo_info = vk::DescriptorBufferInfo::default()
            .buffer(ctx.frame.frame_ubo.buffer)
            .offset(0)
            .range(std::mem::size_of::<crate::descriptor::FrameUBOData>() as vk::DeviceSize);
        let writes = [
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(std::slice::from_ref(&img_info)),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(1)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(std::slice::from_ref(&ubo_info)),
        ];
        unsafe { device.update_descriptor_sets(&writes, &[]) };

        let rp = self.render_pass.expect("render pass");
        let fb = self.framebuffer.expect("framebuffer");
        let pipeline = self.pipeline.as_ref().expect("pipeline");
        let rp_info = vk::RenderPassBeginInfo::default()
            .render_pass(rp)
            .framebuffer(fb)
            .render_area(vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: ctx.extent,
            });
        unsafe {
            device.cmd_begin_render_pass(ctx.cmd, &rp_info, vk::SubpassContents::INLINE);
            device.cmd_bind_pipeline(ctx.cmd, vk::PipelineBindPoint::GRAPHICS, pipeline.pipeline);
            let viewport = vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: ctx.extent.width as f32,
                height: ctx.extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            };
            let scissor = vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: ctx.extent,
            };
            device.cmd_set_viewport(ctx.cmd, 0, std::slice::from_ref(&viewport));
            device.cmd_set_scissor(ctx.cmd, 0, std::slice::from_ref(&scissor));
            device.cmd_bind_descriptor_sets(
                ctx.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                pipeline.layout,
                0,
                std::slice::from_ref(&set),
                &[],
            );
            device.cmd_push_constants(
                ctx.cmd,
                pipeline.layout,
                vk::ShaderStageFlags::FRAGMENT,
                0,
                bytemuck::bytes_of(&self.push),
            );
            device.cmd_draw(ctx.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(ctx.cmd);
        }

        let target_barrier = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_access_mask(vk::AccessFlags::SHADER_READ)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .image(target_image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        unsafe {
            device.cmd_pipeline_barrier(
                ctx.cmd,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                std::slice::from_ref(&target_barrier),
            );
            let copy = vk::ImageCopy::default()
                .src_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .dst_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .extent(vk::Extent3D {
                    width: ctx.extent.width.max(1),
                    height: ctx.extent.height.max(1),
                    depth: 1,
                });
            device.cmd_copy_image(
                ctx.cmd,
                self.scratch_image.expect("scratch image"),
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                target_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                std::slice::from_ref(&copy),
            );
        }
        Ok(())
    }

    fn graph_info(&self) -> PassInfo {
        PassInfo {
            index: usize::MAX,
            name: self.name.clone(),
            kind: PassKind::Post,
            inputs: vec![self.input_handle],
            outputs: vec![self.target_handle],
        }
    }
}

/// Ready-to-use SRP compute pass inserted into [`crate::render_graph::RenderGraph`].
///
/// Binds:
/// - `set 0, binding 0`: `ConstantBuffer<FrameUBO>`
/// - `set 0, binding 1`: `RWTexture2D<float4>` storage image (`target_handle`, defaults to `FORWARD_COLOR_H`)
/// - `push_constant` (64 bytes, `COMPUTE`): [`CustomPassPush`] (`params[0..4]`)
pub struct ComputeShaderPass {
    name: String,
    comp_spv: Vec<u8>,
    target_handle: ResourceHandle,
    pub push: CustomPassPush,
    pub enabled: bool,
    dispatch_override: Option<[u32; 3]>,
    device: Option<ash::Device>,
    set_layout: Option<vk::DescriptorSetLayout>,
    pool: Option<vk::DescriptorPool>,
    set: Option<vk::DescriptorSet>,
    pipeline: Option<ComputePipeline>,
}

impl ComputeShaderPass {
    /// Create a compute pass from compute SPIR-V bytecode targeting `FORWARD_COLOR_H` with 8x8 dispatch.
    pub fn new(name: impl Into<String>, comp_spv: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            comp_spv,
            target_handle: FORWARD_COLOR_H,
            push: CustomPassPush::default(),
            enabled: true,
            dispatch_override: None,
            device: None,
            set_layout: None,
            pool: None,
            set: None,
            pipeline: None,
        }
    }

    /// Override workgroup counts `[x, y, z]`. `None` uses `ceil(extent / 8)`.
    pub fn with_dispatch(mut self, groups: [u32; 3]) -> Self {
        self.dispatch_override = Some(groups);
        self
    }

    /// Replace the compute SPIR-V bytecode at runtime (rebuilds pipeline on next frame).
    pub fn set_shader_spv(&mut self, comp_spv: Vec<u8>) {
        self.comp_spv = comp_spv;
        self.pipeline = None;
    }

    fn ensure_resources(&mut self, device: &ash::Device) -> Result<()> {
        if self.device.is_none() {
            self.device = Some(device.clone());
        }
        if self.set_layout.is_none() {
            let bindings = [
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(1)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE),
            ];
            let layout = unsafe {
                device.create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
            }
            .context("ComputeShaderPass: create descriptor layout")?;
            self.set_layout = Some(layout);
        }
        if self.pool.is_none() {
            let pool_sizes = [
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::UNIFORM_BUFFER,
                    descriptor_count: 1,
                },
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_IMAGE,
                    descriptor_count: 1,
                },
            ];
            let pool = unsafe {
                device.create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1)
                        .pool_sizes(&pool_sizes),
                    None,
                )
            }
            .context("ComputeShaderPass: create descriptor pool")?;
            let layout = self.set_layout.expect("layout created above");
            let sets = unsafe {
                device.allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(pool)
                        .set_layouts(std::slice::from_ref(&layout)),
                )
            }
            .context("ComputeShaderPass: allocate descriptor set")?;
            self.pool = Some(pool);
            self.set = Some(sets[0]);
        }
        if self.pipeline.is_none() {
            let layout = self.set_layout.expect("layout created above");
            let comp = shader::load_shader_module(device, &self.comp_spv)
                .context("ComputeShaderPass: load compute shader")?;
            let push = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
                .offset(0)
                .size(std::mem::size_of::<CustomPassPush>() as u32)];
            let entry = std::ffi::CString::new("computeMain").unwrap();
            let pipeline = ComputePipeline::new(
                device,
                comp,
                entry.as_c_str(),
                std::slice::from_ref(&layout),
                &push,
            )
            .context("ComputeShaderPass: create compute pipeline")?;
            unsafe { device.destroy_shader_module(comp, None) };
            self.pipeline = Some(pipeline);
        }
        Ok(())
    }
}

impl Drop for ComputeShaderPass {
    fn drop(&mut self) {
        self.pipeline = None;
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if let Some(pool) = self.pool.take() {
            unsafe { device.destroy_descriptor_pool(pool, None) };
        }
        if let Some(layout) = self.set_layout.take() {
            unsafe { device.destroy_descriptor_set_layout(layout, None) };
        }
    }
}

impl RenderPassNode for ComputeShaderPass {
    fn name(&self) -> &str {
        &self.name
    }

    fn setup(&mut self, graph: &mut RenderGraphBuilder, _settings: &RenderSettings) {
        graph.write_usage(ResourceUsage {
            handle: self.target_handle,
            access: vk::AccessFlags::SHADER_WRITE,
            layout: vk::ImageLayout::GENERAL,
            stage: vk::PipelineStageFlags::COMPUTE_SHADER,
        });
    }

    fn execute(
        &mut self,
        ctx: &RenderContext,
        resources: &mut crate::render_graph::GraphResources,
    ) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let Some(view) = resources.published_view(self.target_handle) else {
            return Ok(());
        };
        self.ensure_resources(ctx.device)?;
        let set = self.set.expect("set");
        let ubo_info = vk::DescriptorBufferInfo::default()
            .buffer(ctx.frame.frame_ubo.buffer)
            .offset(0)
            .range(std::mem::size_of::<crate::descriptor::FrameUBOData>() as vk::DeviceSize);
        let img_info = vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::GENERAL);
        let writes = [
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(std::slice::from_ref(&ubo_info)),
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(1)
                .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                .image_info(std::slice::from_ref(&img_info)),
        ];
        unsafe { ctx.device.update_descriptor_sets(&writes, &[]) };

        let pipeline = self.pipeline.as_ref().expect("pipeline");
        let [gx, gy, gz] = self.dispatch_override.unwrap_or([
            ctx.extent.width.div_ceil(8).max(1),
            ctx.extent.height.div_ceil(8).max(1),
            1,
        ]);
        unsafe {
            ctx.device.cmd_bind_pipeline(
                ctx.cmd,
                vk::PipelineBindPoint::COMPUTE,
                pipeline.pipeline,
            );
            ctx.device.cmd_bind_descriptor_sets(
                ctx.cmd,
                vk::PipelineBindPoint::COMPUTE,
                pipeline.layout,
                0,
                std::slice::from_ref(&set),
                &[],
            );
            ctx.device.cmd_push_constants(
                ctx.cmd,
                pipeline.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                bytemuck::bytes_of(&self.push),
            );
            ctx.device.cmd_dispatch(ctx.cmd, gx, gy, gz);
        }
        Ok(())
    }

    fn graph_info(&self) -> PassInfo {
        PassInfo {
            index: usize::MAX,
            name: self.name.clone(),
            kind: PassKind::Unknown,
            inputs: Vec::new(),
            outputs: vec![self.target_handle],
        }
    }
}
