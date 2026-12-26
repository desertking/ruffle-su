use crate::backend::RenderTargetMode;
use crate::blend::{BlendType, TrivialBlend};
use crate::buffer_pool::TexturePool;
use crate::mesh::{DrawType, Mesh, as_mesh};
use crate::surface::Surface;
use crate::surface::bounds::{
    Bounds, LayerArea, content_bounds, is_transparent, move_to_region, region_matrix,
};
use crate::surface::buffers::{ChunkBufferBuilder, ChunkBuffers, DrawOffsets, DrawVertices};
use crate::surface::chunk::{BlendCommand, Chunk, DrawCommand};
use crate::surface::mask::{MaskMode, MaskState};
use crate::surface::target::{CommandTarget, PoolOrArcTexture};
use crate::{Descriptors, PosUvVertex, as_texture};
use ruffle_render::backend::ShapeHandle;
use ruffle_render::bitmap::{BitmapHandle, PixelRegion, PixelSnapping};
use ruffle_render::commands::{Command, CommandHandler, CommandList, RenderBlendMode};
use ruffle_render::lines::{emulate_line, emulate_line_rect};
use ruffle_render::matrix::Matrix;
use ruffle_render::quality::StageQuality;
use ruffle_render::transform::Transform;
use std::mem;
use swf::{BlendMode, Color, ColorTransform, Twips};
use wgpu::Backend;
use wgpu_profiler::Scope;

#[derive(Copy, Clone)]
pub enum LayerRef<'a> {
    None,
    Current,
    Parent(&'a CommandTarget),
}

/// Replaces every blend with a RenderBitmap, with the subcommands rendered out to a temporary texture
/// Every complex blend will be its own item, but every other draw will be chunked together
#[expect(clippy::too_many_arguments)]
pub fn chunk_blends<'encoder, 'global: 'encoder>(
    commands: CommandList,
    descriptors: &'encoder Descriptors,
    staging_belt: &'encoder mut wgpu::util::StagingBelt,
    chunk_buffers: &'encoder mut ChunkBuffers,
    draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
    meshes: &'encoder Vec<Mesh>,
    quality: StageQuality,
    width: u32,
    height: u32,
    nearest_layer: LayerRef,
    texture_pool: &'encoder mut TexturePool,
) -> Vec<Chunk> {
    WgpuCommandHandler::new(
        descriptors,
        staging_belt,
        chunk_buffers,
        draw_encoder,
        meshes,
        quality,
        width,
        height,
        nearest_layer,
        texture_pool,
    )
    .chunk_blends(commands)
}

struct WgpuCommandHandler<'encoder, 'global: 'encoder> {
    descriptors: &'encoder Descriptors,
    quality: StageQuality,
    width: u32,
    height: u32,
    nearest_layer: LayerRef<'encoder>,
    meshes: &'encoder Vec<Mesh>,
    staging_belt: &'encoder mut wgpu::util::StagingBelt,
    chunk_buffers: &'encoder mut ChunkBuffers,
    draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
    texture_pool: &'encoder mut TexturePool,
    emulate_lines: bool,

    result: Vec<Chunk>,
    blends: Vec<BlendCommand>,
    postponed_blends: Vec<(BlendCommand, Bounds)>,
    current: Vec<DrawCommand>,
    chunk_buffer_builder: ChunkBufferBuilder,
    needs_stencil: bool,
    mask_state: MaskState,
}

impl<'encoder, 'global: 'encoder> WgpuCommandHandler<'encoder, 'global> {
    #[expect(clippy::too_many_arguments)]
    fn new(
        descriptors: &'encoder Descriptors,
        staging_belt: &'encoder mut wgpu::util::StagingBelt,
        chunk_buffers: &'encoder mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        meshes: &'encoder Vec<Mesh>,
        quality: StageQuality,
        width: u32,
        height: u32,
        nearest_layer: LayerRef<'encoder>,
        texture_pool: &'encoder mut TexturePool,
    ) -> Self {
        let chunk_buffer_builder = ChunkBufferBuilder::new(chunk_buffers, &descriptors.limits);

        // DirectX does support drawing lines, but it's very inconsistent.
        // With MSAA, lines have 1.4px thickness, which makes them too thick.
        // Without MSAA, lines have 1px thickness, but their placement is sometimes off.
        let emulate_lines = descriptors.backend == Backend::Dx12;

        Self {
            descriptors,
            quality,
            width,
            height,
            nearest_layer,
            meshes,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            texture_pool,
            emulate_lines,

            result: vec![],
            blends: vec![],
            postponed_blends: vec![],
            current: vec![],
            chunk_buffer_builder,
            needs_stencil: false,
            mask_state: MaskState::empty(),
        }
    }

    /// Replaces every blend with a RenderBitmap, with the subcommands rendered out to a temporary texture
    /// Every complex blend will be its own item, but every other draw will be chunked together
    fn chunk_blends(mut self, commands: CommandList) -> Vec<Chunk> {
        commands.execute(&mut self);

        self.apply_postponed_blends();
        self.finish_chunk();

        self.result
    }

    fn finish_chunk(&mut self) {
        if self.current.is_empty() && self.blends.is_empty() {
            return;
        }
        self.result.push(Chunk::Draw {
            blends: mem::take(&mut self.blends),
            chunk: mem::take(&mut self.current),
            needs_stencil: self.needs_stencil,
            chunk_buffer_builder: mem::replace(
                &mut self.chunk_buffer_builder,
                ChunkBufferBuilder::new(self.chunk_buffers, &self.descriptors.limits),
            ),
        });
        self.needs_stencil = self.mask_state.count > 0;
    }

    fn apply_postponed_blends(&mut self) {
        if self.postponed_blends.is_empty() {
            return;
        }
        self.finish_chunk();
        self.blends = mem::take(&mut self.postponed_blends)
            .into_iter()
            .map(|(blend, _)| blend)
            .collect();
    }

    fn prepare_drawing(&mut self, bounds: impl FnOnce() -> Bounds) {
        if self.postponed_blends.is_empty() {
            return;
        }
        let bounds = bounds();
        if self
            .postponed_blends
            .iter()
            .any(|(_, blend_bounds)| blend_bounds.touches(bounds))
        {
            self.apply_postponed_blends();
        }
    }

    fn postpone_blend(&mut self, blend: BlendCommand, bounds: Bounds) {
        self.prepare_drawing(|| bounds);
        self.postponed_blends.push((blend, bounds));
    }

    fn push_command(&mut self, command: DrawCommand) {
        if let Some(existing) = self.current.last_mut()
            && existing.try_merge(&command)
        {
            return;
        }
        self.current.push(command);
    }

    fn add_to_current(
        &mut self,
        transform: &Transform,
        instance: &mut Option<u32>,
        vertices: DrawVertices,
        command_builder: impl FnOnce(DrawOffsets) -> DrawCommand,
    ) {
        let result = match *instance {
            Some(existing) => Ok(existing),
            None => self.chunk_buffer_builder.add_transform(transform),
        };
        let result = match result {
            Ok(new_instance) => {
                *instance = Some(new_instance);
                self.chunk_buffer_builder
                    .add_draw(&self.descriptors.quad, new_instance, vertices)
            }
            Err(e) => Err((e, vertices)),
        };

        match result {
            Ok(offsets) => {
                self.push_command(command_builder(offsets));
            }
            Err((_, vertices)) => {
                self.finish_chunk();
                // The transform may already have been written to the old builder, but it's not valid
                // in the new one - so we must write it again.
                let new_instance = self
                    .chunk_buffer_builder
                    .add_transform(transform)
                    .expect("Buffer must be able to fit a new transform, it was just emptied");
                *instance = Some(new_instance);
                let offsets = self
                    .chunk_buffer_builder
                    .add_draw(&self.descriptors.quad, new_instance, vertices)
                    .expect("Buffer must be able to fit a new thing, it was just emptied");
                self.push_command(command_builder(offsets));
            }
        }
    }

    fn layer_surface(&self, region: Option<PixelRegion>) -> Surface {
        let (width, height) = region.map_or((self.width, self.height), |region| {
            (region.width(), region.height())
        });
        Surface::new(
            self.descriptors,
            self.quality,
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
        )
    }

    fn layer_matrix(&self, region: Option<PixelRegion>) -> Matrix {
        region.map_or_else(
            || Matrix::scale(self.width as f32, self.height as f32),
            region_matrix,
        )
    }

    fn is_invisible(&self, transform: &Transform) -> bool {
        matches!(
            self.mask_state.mode,
            MaskMode::NoMask | MaskMode::DrawMaskedContent
        ) && is_transparent(&transform.color_transform)
    }

    fn render_bitmap_with_blend(
        &mut self,
        bitmap: BitmapHandle,
        mut transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
        blend_mode: TrivialBlend,
    ) {
        if self.is_invisible(&transform) {
            return;
        }
        let texture = as_texture(&bitmap);

        pixel_snapping.apply(&mut transform.matrix);
        self.prepare_drawing(|| {
            if transform.perspective_projection.is_some() || transform.tz != 0.0 {
                return Bounds::EVERYTHING;
            }
            Bounds::from_size(region.width() as f32, region.height() as f32)
                .transformed(&transform.matrix)
        });
        transform.matrix *= Matrix::scale(region.width() as f32, region.height() as f32);

        let binds = texture.bind_group(
            false,
            smoothing,
            &self.descriptors.device,
            &self.descriptors.bind_layouts.bitmap,
            bitmap.clone(),
            &self.descriptors.bitmap_samplers,
        );

        let command_builder = |draw_offsets| DrawCommand::RenderTexture {
            _texture: Some(PoolOrArcTexture::Manual((
                texture.texture.clone(),
                texture.view.clone(),
            ))),
            binds: binds.bind_group.clone(),
            draw_offsets,
            blend_mode,
            render_stage3d: false,
        };

        let texture_width = texture.texture.width();
        let texture_height = texture.texture.height();

        if region.x_min == 0
            && region.y_min == 0
            && region.width() == texture_width
            && region.height() == texture_height
        {
            // Special case "full texture" so that we can merge subsequent draw calls
            self.add_to_current(
                &transform,
                &mut None,
                DrawVertices::PosUvQuad,
                command_builder,
            );
        } else {
            let (u0, u1, v0, v1) = (
                region.x_min as f32 / texture_width as f32,
                region.x_max as f32 / texture_width as f32,
                region.y_min as f32 / texture_height as f32,
                region.y_max as f32 / texture_height as f32,
            );
            let vertices = &[
                PosUvVertex::new(0.0, 0.0, u0, v0, 1.0),
                PosUvVertex::new(1.0, 0.0, u1, v0, 1.0),
                PosUvVertex::new(1.0, 1.0, u1, v1, 1.0),
                PosUvVertex::new(0.0, 1.0, u0, v1, 1.0),
            ];
            self.add_to_current(
                &transform,
                &mut None,
                DrawVertices::CustomPosUvQuad(bytemuck::cast_slice(vertices)),
                command_builder,
            );
        };
    }
}

impl CommandHandler for WgpuCommandHandler<'_, '_> {
    fn blend(&mut self, mut commands: CommandList, blend_mode: RenderBlendMode) {
        if let RenderBlendMode::Builtin(mode) = blend_mode {
            if mode != BlendMode::Alpha && is_transparent_content(&commands.commands) {
                return;
            }
            if matches!(mode, BlendMode::Normal | BlendMode::Layer)
                && is_plain_layer_content(&commands.commands)
            {
                commands.execute(self);
                return;
            }
            if let BlendType::Trivial(trivial) = BlendType::from(RenderBlendMode::Builtin(mode))
                && let [Command::RenderBitmap { .. }] = commands.commands.as_slice()
                && let Some(Command::RenderBitmap {
                    bitmap,
                    transform,
                    smoothing,
                    pixel_snapping,
                    region,
                }) = commands.commands.pop()
            {
                self.render_bitmap_with_blend(
                    bitmap,
                    transform,
                    smoothing,
                    pixel_snapping,
                    region,
                    trivial,
                );
                return;
            }
        }
        let area = match &blend_mode {
            RenderBlendMode::Shader(_)
            | RenderBlendMode::Builtin(BlendMode::Alpha | BlendMode::Erase) => LayerArea::Full,
            _ => LayerArea::for_blend(&commands, self.width, self.height),
        };
        let bounds = match area {
            LayerArea::Part(_) => content_bounds(&commands.commands),
            _ => Bounds::EVERYTHING,
        };
        let region = match area {
            LayerArea::Empty => return,
            LayerArea::Full => None,
            LayerArea::Part(region) => {
                commands = move_to_region(commands, region);
                Some(region)
            }
        };
        let surface = self.layer_surface(region);
        let target_layer = if let RenderBlendMode::Builtin(BlendMode::Layer) = &blend_mode {
            LayerRef::Current
        } else {
            self.nearest_layer
        };
        let blend_type = BlendType::from(blend_mode);
        let clear_color = blend_type.default_color();
        let target = surface.draw_commands(
            RenderTargetMode::FreshWithColor(clear_color),
            self.descriptors,
            self.meshes,
            commands,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            target_layer,
            self.texture_pool,
        );
        target.ensure_cleared(self.draw_encoder);

        // We currently do not support shader blends in masks. In order not to
        // break other parts of the scene, we just fall back to a normal blend.
        //
        // TODO Add support for shader blends in masks.
        let is_shader_blend_in_mask =
            self.mask_state.count > 0 && matches!(blend_type, BlendType::Shader(_));
        let blend_type = if is_shader_blend_in_mask {
            BlendType::Trivial(TrivialBlend::Normal)
        } else {
            blend_type
        };

        match blend_type {
            BlendType::Trivial(blend_mode) => {
                self.prepare_drawing(|| bounds);
                let transform = Transform {
                    matrix: self.layer_matrix(region),
                    tz: 0.0,
                    color_transform: Default::default(),
                    perspective_projection: None,
                };
                let texture = target.take_color_texture();
                let bind_group =
                    self.descriptors
                        .device
                        .create_bind_group(&wgpu::BindGroupDescriptor {
                            layout: &self.descriptors.bind_layouts.bitmap,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(texture.view()),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::Sampler(
                                        self.descriptors.bitmap_samplers.get_sampler(false, false),
                                    ),
                                },
                            ],
                            label: None,
                        });
                self.add_to_current(
                    &transform,
                    &mut None,
                    DrawVertices::PosUvQuad,
                    |draw_offsets| DrawCommand::RenderTexture {
                        _texture: Some(texture),
                        binds: bind_group,
                        draw_offsets,
                        blend_mode,
                        render_stage3d: false,
                    },
                );
            }
            BlendType::Complex(blend_mode) => {
                self.postpone_blend(
                    BlendCommand {
                        texture: target.take_color_texture(),
                        blend_mode,
                        region,
                    },
                    bounds,
                );
            }
            BlendType::Shader(shader) => {
                self.apply_postponed_blends();
                self.finish_chunk();
                self.result.push(Chunk::ShaderBlend {
                    texture: target.take_color_texture(),
                    shader,
                });
            }
        }
    }

    fn render_bitmap(
        &mut self,
        bitmap: BitmapHandle,
        transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
    ) {
        self.render_bitmap_with_blend(
            bitmap,
            transform,
            smoothing,
            pixel_snapping,
            region,
            TrivialBlend::Normal,
        );
    }

    fn render_stage3d(&mut self, bitmap: BitmapHandle, mut transform: Transform) {
        self.prepare_drawing(|| Bounds::EVERYTHING);
        {
            let texture = as_texture(&bitmap);
            transform.matrix *= Matrix::scale(
                texture.texture.width() as f32,
                texture.texture.height() as f32,
            );
        }
        let texture = as_texture(&bitmap);

        let binds = texture.bind_group(
            false,
            false,
            &self.descriptors.device,
            &self.descriptors.bind_layouts.bitmap,
            bitmap.clone(),
            &self.descriptors.bitmap_samplers,
        );
        self.add_to_current(
            &transform,
            &mut None,
            DrawVertices::PosUvQuad,
            |draw_offsets| DrawCommand::RenderTexture {
                _texture: Some(PoolOrArcTexture::Manual((
                    texture.texture.clone(),
                    texture.view.clone(),
                ))),
                draw_offsets,
                blend_mode: TrivialBlend::Normal,
                render_stage3d: true,
                binds: binds.bind_group.clone(),
            },
        );
    }

    fn render_shape(&mut self, shape: ShapeHandle, transform: Transform) {
        if self.is_invisible(&transform) {
            return;
        }
        let mesh = as_mesh(&shape);
        self.prepare_drawing(|| {
            if transform.perspective_projection.is_some() || transform.tz != 0.0 {
                return Bounds::EVERYTHING;
            }
            mesh.bounds.transformed(&transform.matrix)
        });
        let mut instance = None;
        for draw in &mesh.draws {
            let indices = if self.mask_state.mode != MaskMode::DrawMaskStencil
                && self.mask_state.mode != MaskMode::ClearMaskStencil
            {
                draw.indices.clone()
            } else {
                // Omit strokes when drawing a mask stencil.
                draw.mask_indices.clone()
            };
            if indices.is_empty() {
                continue;
            }

            let vertices = DrawVertices::CustomBuffers {
                vertex_buffer: mesh.vertex_buffer.clone(),
                vertex_range: draw.vertices.clone(),
                index_buffer: mesh.index_buffer.clone(),
                indices,
            };
            match &draw.draw_type {
                DrawType::Color => {
                    self.add_to_current(&transform, &mut instance, vertices, |draw_offsets| {
                        DrawCommand::DrawColor { draw_offsets }
                    });
                }
                DrawType::Gradient { bind_group } => {
                    self.add_to_current(&transform, &mut instance, vertices, |draw_offsets| {
                        DrawCommand::RenderGradient {
                            bind_group: bind_group.clone(),
                            draw_offsets,
                        }
                    });
                }
                DrawType::Bitmap { binds } => {
                    self.add_to_current(&transform, &mut instance, vertices, |draw_offsets| {
                        DrawCommand::RenderTexture {
                            _texture: None,
                            binds: binds.bind_group.clone(),
                            blend_mode: TrivialBlend::Normal,
                            render_stage3d: false,
                            draw_offsets,
                        }
                    });
                }
            }
        }
    }

    fn draw_rect(&mut self, color: Color, matrix: Matrix) {
        self.prepare_drawing(|| Bounds::from_size(1.0, 1.0).transformed(&matrix));
        self.add_to_current(
            &Transform {
                matrix,
                tz: 0.0,
                color_transform: ColorTransform::multiply_from(color),
                perspective_projection: None,
            },
            &mut None,
            DrawVertices::PosColorQuad,
            |draw_offsets| DrawCommand::DrawColor { draw_offsets },
        );
    }

    fn draw_line(&mut self, color: Color, mut matrix: Matrix) {
        if self.emulate_lines {
            let mut cl = CommandList::new();
            emulate_line(&mut cl, color, matrix);
            cl.execute(self);
        } else {
            self.prepare_drawing(|| Bounds::EVERYTHING);
            matrix.tx += Twips::HALF_PX;
            matrix.ty += Twips::HALF_PX;
            self.add_to_current(
                &Transform {
                    matrix,
                    tz: 0.0,
                    color_transform: ColorTransform::multiply_from(color),
                    perspective_projection: None,
                },
                &mut None,
                DrawVertices::Line,
                |draw_offsets| DrawCommand::DrawLine { draw_offsets },
            );
        }
    }

    fn draw_line_rect(&mut self, color: Color, mut matrix: Matrix) {
        if self.emulate_lines {
            let mut cl = CommandList::new();
            emulate_line_rect(&mut cl, color, matrix);
            cl.execute(self);
        } else {
            self.prepare_drawing(|| Bounds::EVERYTHING);
            matrix.tx += Twips::HALF_PX;
            matrix.ty += Twips::HALF_PX;
            self.add_to_current(
                &Transform {
                    matrix,
                    tz: 0.0,
                    color_transform: ColorTransform::multiply_from(color),
                    perspective_projection: None,
                },
                &mut None,
                DrawVertices::RectLine,
                |draw_offsets| DrawCommand::DrawLine { draw_offsets },
            );
        }
    }

    fn push_mask(&mut self) {
        self.apply_postponed_blends();
        self.needs_stencil = true;
        self.mask_state.push_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn activate_mask(&mut self) {
        self.apply_postponed_blends();
        self.needs_stencil = true;
        self.mask_state.activate_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn deactivate_mask(&mut self) {
        self.apply_postponed_blends();
        self.needs_stencil = true;
        self.mask_state.deactivate_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn pop_mask(&mut self) {
        self.apply_postponed_blends();
        self.needs_stencil = true;
        self.mask_state.pop_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn render_alpha_mask(
        &mut self,
        mut maskee_commands: CommandList,
        mut mask_commands: CommandList,
    ) {
        let area =
            LayerArea::for_alpha_mask(&maskee_commands, &mask_commands, self.width, self.height);
        self.prepare_drawing(|| match area {
            LayerArea::Part(_) => content_bounds(&maskee_commands.commands),
            _ => Bounds::EVERYTHING,
        });
        let region = match area {
            LayerArea::Empty => return,
            LayerArea::Full => None,
            LayerArea::Part(region) => {
                maskee_commands = move_to_region(maskee_commands, region);
                mask_commands = move_to_region(mask_commands, region);
                Some(region)
            }
        };
        let surface = self.layer_surface(region);

        let maskee = surface.draw_commands(
            RenderTargetMode::FreshWithColor(wgpu::Color::TRANSPARENT),
            self.descriptors,
            self.meshes,
            maskee_commands,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            LayerRef::None,
            self.texture_pool,
        );
        maskee.ensure_cleared(self.draw_encoder);
        let matrix = self.layer_matrix(region);
        let maskee = maskee.take_color_texture();

        let mask = surface.draw_commands(
            RenderTargetMode::FreshWithColor(wgpu::Color::TRANSPARENT),
            self.descriptors,
            self.meshes,
            mask_commands,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            LayerRef::None,
            self.texture_pool,
        );
        mask.ensure_cleared(self.draw_encoder);
        let mask = mask.take_color_texture();

        let binds = self
            .descriptors
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &self.descriptors.bind_layouts.alpha_mask,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(maskee.view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(mask.view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(
                            self.descriptors.bitmap_samplers.get_sampler(false, false),
                        ),
                    },
                ],
                label: None,
            });

        self.add_to_current(
            &Transform {
                matrix,
                tz: 0.0,
                color_transform: Default::default(),
                perspective_projection: None,
            },
            &mut None,
            DrawVertices::PosQuad,
            |draw_offsets| DrawCommand::RenderAlphaMask {
                maskee,
                mask,
                binds,
                draw_offsets,
            },
        );
    }
}

fn is_transparent_content(commands: &[Command]) -> bool {
    commands.iter().all(|command| match command {
        Command::RenderBitmap { transform, .. } | Command::RenderShape { transform, .. } => {
            is_transparent(&transform.color_transform)
        }
        Command::DrawRect { color, .. }
        | Command::DrawLine { color, .. }
        | Command::DrawLineRect { color, .. } => color.a == 0,
        Command::RenderAlphaMask {
            maskee_commands, ..
        } => is_transparent_content(&maskee_commands.commands),
        Command::PushMask | Command::ActivateMask | Command::DeactivateMask | Command::PopMask => {
            true
        }
        Command::Blend(inner, RenderBlendMode::Builtin(_)) => {
            is_transparent_content(&inner.commands)
        }
        Command::Blend(_, RenderBlendMode::Shader(_)) | Command::RenderStage3D { .. } => false,
    })
}

fn is_plain_layer_content(commands: &[Command]) -> bool {
    commands.iter().all(|command| match command {
        Command::RenderBitmap { .. }
        | Command::RenderShape { .. }
        | Command::DrawRect { .. }
        | Command::DrawLine { .. }
        | Command::DrawLineRect { .. } => true,
        Command::Blend(inner, RenderBlendMode::Builtin(BlendMode::Normal | BlendMode::Layer)) => {
            is_plain_layer_content(&inner.commands)
        }
        _ => false,
    })
}
