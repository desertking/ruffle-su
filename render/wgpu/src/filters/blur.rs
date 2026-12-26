use crate::backend::RenderTargetMode;
use crate::buffer_pool::TexturePool;
use crate::descriptors::Descriptors;
use crate::filters::{FilterSource, FilterVertex, VERTEX_BUFFERS_DESCRIPTION_FILTERS};
use crate::surface::target::CommandTarget;
use crate::utils::SampleCountMap;
use bytemuck::{Pod, Zeroable};
use std::sync::OnceLock;
use swf::BlurFilter as BlurFilterArgs;
use wgpu::util::StagingBelt;
use wgpu::{BufferSlice, CommandEncoder, RenderPipeline, TextureView};

/// This is a 1:1 match of `struct Filter` in `blur.wgsl`. See that, and the usage below, for more info.
/// Since WebGL requires 16 byte struct size (alignment), some of these fields (namely m2 and last_weight)
/// are passed in precomputed, even though they are trivial to get (addition/multiplication by constant).
/// The struct would have to be padded with dummy data otherwise anyway - these are at least useful.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable, PartialEq)]
struct BlurUniform {
    direction: [f32; 2],
    full_size: f32,
    m: f32,
    m2: f32,
    first_weight: f32,
    last_offset: f32,
    last_weight: f32,
}

pub const MAX_APPROXIMATE_STRENGTH: f32 = 3.0;
const MAX_MERGED_PASSES: usize = 3;
const MAX_MERGED_TAPS: usize = 18;
const MAX_MERGED_KERNEL: usize = MAX_MERGED_TAPS * 2;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable, PartialEq)]
struct MergedBlurUniform {
    direction: [f32; 2],
    tap_count: f32,
    bias: f32,
    taps: [[f32; 2]; MAX_MERGED_TAPS],
}

struct MergedKernel {
    tap_count: f32,
    taps: [[f32; 2]; MAX_MERGED_TAPS],
}

impl MergedKernel {
    fn new(full_size: f32, num_passes: usize) -> Option<Self> {
        let (m, alpha) = kernel_shape(full_size);
        let width = m as usize * 2 + 3;
        if !(2..=MAX_MERGED_PASSES).contains(&num_passes)
            || (width - 1) * num_passes + 1 > MAX_MERGED_KERNEL
        {
            return None;
        }

        let mut weights = [0.0f32; MAX_MERGED_KERNEL];
        weights[0] = 1.0;
        let mut len = 1;
        for _ in 0..num_passes {
            let mut next = [0.0f32; MAX_MERGED_KERNEL];
            for (i, weight) in weights[..len].iter().enumerate() {
                for j in 0..width {
                    let edge = j == 0 || j == width - 1;
                    next[i + j] += weight * if edge { alpha } else { 1.0 } / full_size;
                }
            }
            weights = next;
            len += width - 1;
        }

        let center = (len / 2) as f32;
        let mut taps = [[0.0; 2]; MAX_MERGED_TAPS];
        for (i, (tap, pair)) in taps.iter_mut().zip(weights[..len].chunks(2)).enumerate() {
            let second = pair.get(1).copied().unwrap_or_default();
            let weight = pair[0] + second;
            if weight > 0.0 {
                *tap = [(i * 2) as f32 - center + second / weight, weight];
            }
        }
        Some(Self {
            tap_count: len.div_ceil(4) as f32,
            taps,
        })
    }
}

fn kernel_shape(full_size: f32) -> (f32, f32) {
    // This is how much the blur "extends past" the center pixel to either side.
    let radius = (full_size - 1.0) / 2.0;

    // This is how many simple double-1 weighted pixel pairs we can sample in the center.
    // Note how we're not using floor() here. This is to guarantee that alpha is not 0 when
    // radius is a whole number: That would cause the division below to end the universe,
    // and more importantly, also waste at least one sampling of the texture (the first one).
    // This way, alpha is 1 instead in those cases (with m being one smaller), and the last
    // two samplings can be fused into one, at the right place and with the right weight.
    let m = radius.ceil() - 1.0;
    // Not the transparency kind. It's almost the fractional part of radius.
    // If radius is a whole number, however, it's 1 instead of 0.
    // The rounding is done to imitate the fixed-point calculations in Flash Player,
    // improving emulation accuracy somewhat.
    let alpha = ((radius - m) * 255.0).floor() / 255.0;
    (m, alpha)
}

pub struct BlurFilter {
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    vertex_buffer: wgpu::Buffer,
    uniform_buffer: wgpu::Buffer,
    merged_bind_group_layout: wgpu::BindGroupLayout,
    merged_pipeline_layout: wgpu::PipelineLayout,
    merged_uniform_buffer: wgpu::Buffer,
    merged_uniform_size: wgpu::BufferSize,
    merged_pipelines: SampleCountMap<OnceLock<wgpu::RenderPipeline>>,
    vertices_size: wgpu::BufferSize,
    uniform_size: wgpu::BufferSize,
    pipelines: SampleCountMap<OnceLock<wgpu::RenderPipeline>>,
}

impl BlurFilter {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniform_size = std::mem::size_of::<BlurUniform>() as u64;
        let (bind_group_layout, pipeline_layout, uniform_buffer) =
            Self::create_layout(device, uniform_size);
        let merged_uniform_size = std::mem::size_of::<MergedBlurUniform>() as u64;
        let (merged_bind_group_layout, merged_pipeline_layout, merged_uniform_buffer) =
            Self::create_layout(device, merged_uniform_size);

        let vertices_size = std::mem::size_of::<[FilterVertex; 4]>() as u64;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: vertices_size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipelines: Default::default(),
            pipeline_layout,
            vertex_buffer,
            uniform_buffer,
            bind_group_layout,
            merged_bind_group_layout,
            merged_pipeline_layout,
            merged_uniform_buffer,
            merged_uniform_size: wgpu::BufferSize::new(merged_uniform_size)
                .expect("Definitely not zero."),
            merged_pipelines: Default::default(),
            vertices_size: wgpu::BufferSize::new(vertices_size).expect("Definitely not zero."),
            uniform_size: wgpu::BufferSize::new(uniform_size).expect("Definitely not zero."),
        }
    }

    fn create_layout(
        device: &wgpu::Device,
        uniform_size: u64,
    ) -> (wgpu::BindGroupLayout, wgpu::PipelineLayout, wgpu::Buffer) {
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(uniform_size),
                    },
                    count: None,
                },
            ],
            label: create_debug_label!("Blur filter binds (with buffer)").as_deref(),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: uniform_size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        (bind_group_layout, pipeline_layout, uniform_buffer)
    }

    fn pipeline(
        &self,
        descriptors: &Descriptors,
        msaa_sample_count: u32,
        merged: bool,
    ) -> &wgpu::RenderPipeline {
        let (pipelines, layout, module) = if merged {
            (
                &self.merged_pipelines,
                &self.merged_pipeline_layout,
                &descriptors.shaders.blur_merged_filter,
            )
        } else {
            (
                &self.pipelines,
                &self.pipeline_layout,
                &descriptors.shaders.blur_filter,
            )
        };
        pipelines.get_or_init(msaa_sample_count, || {
            let label = create_debug_label!("Blur Filter ({} msaa)", msaa_sample_count);
            descriptors
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: label.as_deref(),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some("main_vertex"),
                        buffers: &VERTEX_BUFFERS_DESCRIPTION_FILTERS,
                        compilation_options: Default::default(),
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        strip_index_format: None,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        polygon_mode: wgpu::PolygonMode::default(),
                        unclipped_depth: false,
                        conservative: false,
                    },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState {
                        count: msaa_sample_count,
                        mask: !0,
                        alpha_to_coverage_enabled: false,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module,
                        entry_point: Some("main_fragment"),
                        targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                        compilation_options: Default::default(),
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        })
    }

    pub fn apply(
        &self,
        descriptors: &Descriptors,
        texture_pool: &mut TexturePool,
        draw_encoder: &mut wgpu::CommandEncoder,
        staging_belt: &mut StagingBelt,
        source: &FilterSource,
        filter: &BlurFilterArgs,
        approximate: bool,
    ) -> Option<CommandTarget> {
        let sample_count = source.texture.sample_count();
        let format = source.texture.format();

        let mut flip = CommandTarget::new(
            descriptors,
            texture_pool,
            wgpu::Extent3d {
                width: source.size.0,
                height: source.size.1,
                depth_or_array_layers: 1,
            },
            format,
            sample_count,
            RenderTargetMode::FreshWithColor(wgpu::Color::TRANSPARENT),
            draw_encoder,
        );
        let mut flop = CommandTarget::new(
            descriptors,
            texture_pool,
            wgpu::Extent3d {
                width: source.size.0,
                height: source.size.1,
                depth_or_array_layers: 1,
            },
            format,
            sample_count,
            RenderTargetMode::FreshWithColor(wgpu::Color::TRANSPARENT),
            draw_encoder,
        );

        staging_belt
            .write_buffer(draw_encoder, &self.vertex_buffer, 0, self.vertices_size)
            .copy_from_slice(bytemuck::cast_slice(&[source.vertices()]));

        let source_view = source.texture.create_view(&Default::default());
        let mut first = true;
        let num_passes = filter.num_passes() as usize;
        let merged = [filter.blur_x, filter.blur_y].map(|strength| {
            let full_size = strength.to_f32().min(255.0);
            if full_size <= 1.0 {
                Some(None)
            } else {
                MergedKernel::new(full_size, num_passes).map(Some)
            }
        });
        let merged = if let ([Some(x), Some(y)], true) = (merged, approximate) {
            Some([x, y])
        } else {
            None
        };
        let pipeline = self.pipeline(descriptors, sample_count, merged.is_some());
        let iterations = if merged.is_some() { 1 } else { num_passes };
        for _ in 0..iterations {
            for i in 0..2 {
                let horizontal = i % 2 == 0;
                let strength = if horizontal {
                    filter.blur_x.to_f32()
                } else {
                    filter.blur_y.to_f32()
                };
                // Full width of the kernel (left edge to right edge)
                let full_size = strength.min(255.0);
                if full_size <= 1.0 {
                    // A width of 1 or less is a noop (it'd just sample itself and nothing else)
                    continue;
                }

                let (previous_view, previous_vertices, previous_width, previous_height) = if first {
                    first = false;
                    (
                        &source_view,
                        self.vertex_buffer.slice(..),
                        source.texture.width() as f32,
                        source.texture.height() as f32,
                    )
                } else {
                    (
                        flip.color_view(),
                        descriptors
                            .quad
                            .vertex_buffer
                            .slice(descriptors.quad.vertices_filter.clone()),
                        flip.width() as f32,
                        flip.height() as f32,
                    )
                };

                let direction = if horizontal {
                    [1.0 / previous_width, 0.0]
                } else {
                    [0.0, 1.0 / previous_height]
                };

                if let Some(kernels) = &merged {
                    let Some(kernel) = &kernels[i] else {
                        continue;
                    };
                    let uniform = MergedBlurUniform {
                        direction,
                        tap_count: kernel.tap_count,
                        bias: (num_passes - 1) as f32 / 2.0,
                        taps: kernel.taps,
                    };
                    staging_belt
                        .write_buffer(
                            draw_encoder,
                            &self.merged_uniform_buffer,
                            0,
                            self.merged_uniform_size,
                        )
                        .copy_from_slice(bytemuck::cast_slice(&[uniform]));
                    self.render_with_uniform_buffers(
                        descriptors,
                        draw_encoder,
                        pipeline,
                        &self.merged_bind_group_layout,
                        &self.merged_uniform_buffer,
                        &flop,
                        previous_view,
                        previous_vertices,
                    );
                    std::mem::swap(&mut flip, &mut flop);
                    continue;
                }

                // See this article for additional information on the fractional blur algorithm, as this
                // implementation was inspired by it: https://fgiesen.wordpress.com/2012/08/01/fast-blurs-2/

                let (m, alpha) = kernel_shape(full_size);

                // These control how and where the last pair of pixels are to be sampled,
                // so that the next-to-last will end up with an effective weight of 1.0,
                // and the last one with a weight of alpha. Note that the offset is relative
                // to the center of the next-to-last sampled pixel, in the range of 0 to 0.5.
                let last_offset = 1.0 / ((1.0 / alpha) + 1.0);
                let last_weight = alpha + 1.0;

                let uniform = BlurUniform {
                    direction,
                    full_size,
                    m,
                    m2: m * 2.0,
                    first_weight: alpha,
                    last_offset,
                    last_weight,
                };
                staging_belt
                    .write_buffer(draw_encoder, &self.uniform_buffer, 0, self.uniform_size)
                    .copy_from_slice(bytemuck::cast_slice(&[uniform]));

                self.render_with_uniform_buffers(
                    descriptors,
                    draw_encoder,
                    pipeline,
                    &self.bind_group_layout,
                    &self.uniform_buffer,
                    &flop,
                    previous_view,
                    previous_vertices,
                );

                std::mem::swap(&mut flip, &mut flop);
            }
        }

        if first {
            // Nothing happened, don't return an empty unused texture
            None
        } else {
            Some(flip)
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn render_with_uniform_buffers(
        &self,
        descriptors: &Descriptors,
        draw_encoder: &mut CommandEncoder,
        pipeline: &RenderPipeline,
        layout: &wgpu::BindGroupLayout,
        uniform_buffer: &wgpu::Buffer,
        destination: &CommandTarget,
        source: &TextureView,
        vertices: BufferSlice,
    ) {
        let filter_group = descriptors
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: create_debug_label!("Filter group").as_deref(),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(
                            descriptors.bitmap_samplers.get_sampler(false, true),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform_buffer.as_entire_binding(),
                    },
                ],
            });

        let mut render_pass = draw_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: create_debug_label!("Blur filter").as_deref(),
            color_attachments: &[destination.color_attachments()],
            ..Default::default()
        });
        render_pass.set_pipeline(pipeline);

        render_pass.set_bind_group(0, &filter_group, &[]);

        render_pass.set_vertex_buffer(0, vertices);
        render_pass.set_index_buffer(
            descriptors.quad.index_buffer.slice(..),
            wgpu::IndexFormat::Uint32,
        );
        render_pass.draw_indexed(descriptors.quad.indices_quad.clone(), 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moments(kernel: &MergedKernel) -> (f32, f32) {
        let sum = kernel.taps.iter().map(|tap| tap[1]).sum();
        let mean = kernel.taps.iter().map(|tap| tap[0] * tap[1]).sum();
        (sum, mean)
    }

    #[test]
    fn merged_kernel_is_normalized_and_centered() {
        for (full_size, num_passes) in [(2.56, 3), (3.0, 2), (4.0, 3), (8.68, 3), (12.0, 2)] {
            let kernel = MergedKernel::new(full_size, num_passes).unwrap();
            let (sum, mean) = moments(&kernel);
            assert!((sum - 1.0).abs() < 0.01, "{full_size} {num_passes} {sum}");
            assert!(mean.abs() < 0.001, "{full_size} {num_passes} {mean}");
        }
    }

    #[test]
    fn wide_kernels_are_not_merged() {
        assert!(MergedKernel::new(4.0, 1).is_none());
        assert!(MergedKernel::new(3.0, 4).is_none());
        assert!(MergedKernel::new(20.0, 3).is_none());
        assert!(MergedKernel::new(255.0, 15).is_none());
    }
}
