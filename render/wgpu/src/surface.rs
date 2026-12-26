pub mod bounds;
pub mod buffers;
mod chunk;
mod commands;
pub mod mask;
pub mod target;

use crate::backend::RenderTargetMode;
use crate::blend::ComplexBlend;
use crate::buffer_pool::TexturePool;
use crate::filters::FilterSource;
use crate::mesh::Mesh;
use crate::pixel_bender::{ShaderMode, run_pixelbender_shader_impl};
use crate::surface::buffers::ChunkBuffers;
pub use crate::surface::commands::LayerRef;
use crate::surface::commands::chunk_blends;
use crate::utils::run_copy_pipeline;
use crate::utils::supported_sample_count;
use crate::{Descriptors, Pipelines};
use chunk::{Chunk, CommandRenderer};
use ruffle_render::commands::CommandList;
use ruffle_render::pixel_bender_support::{ImageInputTexture, PixelBenderShaderArgument};
use ruffle_render::quality::StageQuality;
use std::sync::Arc;
use target::CommandTarget;
use tracing::instrument;
use wgpu_profiler::Scope;

use crate::surface::mask::{MaskMode, MaskState};
use crate::surface::target::BlendBuffer;
use chunk::BlendCommand;
use ruffle_render::bitmap::PixelRegion;

struct PreparedBlend {
    bind_group: wgpu::BindGroup,
    blend_mode: ComplexBlend,
    region: Option<PixelRegion>,
    _parent: Option<BlendBuffer>,
}

#[derive(Debug)]
pub struct Surface {
    size: wgpu::Extent3d,
    quality: StageQuality,
    sample_count: u32,
    pipelines: Arc<Pipelines>,
    format: wgpu::TextureFormat,
}

impl Surface {
    pub fn new(
        descriptors: &Descriptors,
        quality: StageQuality,
        width: u32,
        height: u32,
        frame_buffer_format: wgpu::TextureFormat,
    ) -> Self {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };

        let sample_count = supported_sample_count(
            &descriptors.adapter,
            quality.sample_count(),
            frame_buffer_format,
        );
        let pipelines = descriptors.pipelines(sample_count, frame_buffer_format);
        Self {
            size,
            quality,
            sample_count,
            pipelines,
            format: frame_buffer_format,
        }
    }

    #[expect(clippy::too_many_arguments)]
    #[instrument(level = "debug", skip_all)]
    pub fn draw_commands_and_copy_to<'encoder, 'global: 'encoder>(
        &self,
        frame_view: &wgpu::TextureView,
        render_target_mode: RenderTargetMode,
        descriptors: &'global Descriptors,
        staging_belt: &'global mut wgpu::util::StagingBelt,
        chunk_buffers: &'global mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        meshes: &'global Vec<Mesh>,
        commands: CommandList,
        layer: LayerRef<'encoder>,
        texture_pool: &'global mut TexturePool,
    ) {
        let target = self.draw_commands(
            render_target_mode,
            descriptors,
            meshes,
            commands,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            layer,
            texture_pool,
        );

        run_copy_pipeline(
            descriptors,
            self.format,
            frame_view,
            target.color_view(),
            1,
            draw_encoder,
        );
    }

    #[expect(clippy::too_many_arguments)]
    #[instrument(level = "debug", skip_all)]
    pub fn draw_commands<'encoder, 'global: 'encoder>(
        &self,
        render_target_mode: RenderTargetMode,
        descriptors: &'encoder Descriptors,
        meshes: &'encoder Vec<Mesh>,
        commands: CommandList,
        staging_belt: &'encoder mut wgpu::util::StagingBelt,
        chunk_buffers: &'encoder mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        nearest_layer: LayerRef<'encoder>,
        texture_pool: &'encoder mut TexturePool,
    ) -> CommandTarget {
        let target = CommandTarget::new(
            descriptors,
            texture_pool,
            self.size,
            self.format,
            self.sample_count,
            render_target_mode,
            draw_encoder,
        );

        let mut mask_state = MaskState::empty();
        let chunks = chunk_blends(
            commands,
            descriptors,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            meshes,
            self.quality,
            target.width(),
            target.height(),
            match nearest_layer {
                LayerRef::Current => LayerRef::Parent(&target),
                layer => layer,
            },
            texture_pool,
        );

        for chunk in chunks {
            match chunk {
                Chunk::Draw {
                    blends,
                    chunk,
                    needs_stencil,
                    chunk_buffer_builder,
                } => {
                    chunk_buffer_builder.copy_to(
                        staging_belt,
                        &descriptors.device,
                        draw_encoder,
                        chunk_buffers,
                    );
                    let blends = self.prepare_blends(
                        descriptors,
                        texture_pool,
                        draw_encoder,
                        &target,
                        nearest_layer,
                        &blends,
                    );
                    let mut render_pass = draw_encoder.scoped_render_pass(
                        format!(
                            "Chunked draw calls {}",
                            if needs_stencil {
                                "(with stencil)"
                            } else {
                                "(Stencilless)"
                            }
                        ),
                        wgpu::RenderPassDescriptor {
                            color_attachments: &[target.color_attachments()],
                            depth_stencil_attachment: if needs_stencil {
                                target.stencil_attachment(descriptors, texture_pool)
                            } else {
                                None
                            },
                            ..Default::default()
                        },
                    );
                    render_pass.set_bind_group(0, target.globals().bind_group(), &[]);
                    render_pass.set_bind_group(1, &chunk_buffers.bind_group, &[]);
                    if needs_stencil {
                        mask_state.apply_stencil_reference(&mut render_pass);
                    }
                    if !blends.is_empty() {
                        self.draw_blends(
                            descriptors,
                            &mut render_pass.scope("complex blends"),
                            &blends,
                            needs_stencil.then_some(mask_state.mode),
                        );
                    }
                    let mut renderer = CommandRenderer::new(
                        &self.pipelines,
                        chunk_buffers,
                        &mut mask_state,
                        needs_stencil,
                    );

                    for command in &chunk {
                        renderer.execute(&mut render_pass.scope(command.name()), command);
                    }
                }
                Chunk::ShaderBlend { texture, shader } => {
                    let parent_blend_buffer =
                        target.update_blend_buffer(descriptors, texture_pool, draw_encoder);
                    run_pixelbender_shader_impl(
                        descriptors,
                        shader,
                        ShaderMode::Filter,
                        &[
                            PixelBenderShaderArgument::ImageInput {
                                index: 0,
                                channels: 0xFF,
                                name: "background".to_string(),
                                texture: Some(ImageInputTexture::TextureRef(
                                    parent_blend_buffer.texture(),
                                )),
                            },
                            PixelBenderShaderArgument::ImageInput {
                                index: 1,
                                channels: 0xff,
                                name: "foreground".to_string(),
                                texture: Some(ImageInputTexture::TextureRef(texture.texture())),
                            },
                        ],
                        parent_blend_buffer.texture(),
                        draw_encoder,
                        target.color_attachments(),
                        target.sample_count(),
                        &FilterSource::for_entire_texture(texture.texture()),
                    )
                    .expect("Failed to run PixelBender blend mode");
                }
            }
        }

        // If nothing happened, ensure it's cleared so we don't operate on garbage data
        target.ensure_cleared(draw_encoder);

        target
    }

    fn prepare_blends(
        &self,
        descriptors: &Descriptors,
        texture_pool: &mut TexturePool,
        draw_encoder: &mut wgpu::CommandEncoder,
        target: &CommandTarget,
        nearest_layer: LayerRef,
        blends: &[BlendCommand],
    ) -> Vec<PreparedBlend> {
        let mut result = Vec::with_capacity(blends.len());
        for blend in blends {
            let parent = match blend.blend_mode {
                ComplexBlend::Alpha | ComplexBlend::Erase => match nearest_layer {
                    // An Alpha or Erase with no Layer above it should be ignored
                    LayerRef::None => continue,
                    LayerRef::Current => target,
                    LayerRef::Parent(layer) => layer,
                },
                _ => target,
            };

            let region_buffer = blend
                .region
                .map(|region| parent.copy_region(descriptors, texture_pool, draw_encoder, region));
            let parent_blend_buffer = match &region_buffer {
                Some(buffer) => buffer,
                None => parent.update_blend_buffer(descriptors, texture_pool, draw_encoder),
            };

            let bind_group = descriptors
                .device
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: create_debug_label!("Complex blend binds {:?}", blend.blend_mode)
                        .as_deref(),
                    layout: &descriptors.bind_layouts.blend,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(
                                parent_blend_buffer.view(),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(blend.texture.view()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(
                                descriptors.bitmap_samplers.get_sampler(false, false),
                            ),
                        },
                    ],
                });
            result.push(PreparedBlend {
                bind_group,
                blend_mode: blend.blend_mode,
                region: blend.region,
                _parent: region_buffer,
            });
        }
        result
    }

    fn draw_blends(
        &self,
        descriptors: &Descriptors,
        render_pass: &mut wgpu::RenderPass<'_>,
        blends: &[PreparedBlend],
        mask_mode: Option<MaskMode>,
    ) {
        let quad = &descriptors.quad;
        render_pass.set_vertex_buffer(0, quad.vertex_buffer.slice(quad.vertices_pos.clone()));
        render_pass.set_index_buffer(quad.index_buffer.slice(..), wgpu::IndexFormat::Uint32);

        for blend in blends {
            let pipelines = &self.pipelines.complex_blends[blend.blend_mode];
            render_pass.set_pipeline(match mask_mode {
                Some(mask_mode) => pipelines.pipeline_for(mask_mode),
                None => pipelines.stencilless_pipeline(),
            });
            render_pass.set_bind_group(2, &blend.bind_group, &[]);
            let (x, y, width, height) = match blend.region {
                Some(region) => (region.x_min, region.y_min, region.width(), region.height()),
                None => (0, 0, self.size.width, self.size.height),
            };
            render_pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
            render_pass.draw_indexed(quad.indices_quad.clone(), 0, 0..1);
        }

        render_pass.set_viewport(
            0.0,
            0.0,
            self.size.width as f32,
            self.size.height as f32,
            0.0,
            1.0,
        );
    }

    pub fn quality(&self) -> StageQuality {
        self.quality
    }

    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    pub fn size(&self) -> wgpu::Extent3d {
        self.size
    }
}
