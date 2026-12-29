use ruffle_render::backend::{RenderBackend, ShapeHandle};
use ruffle_render::bitmap::{
    Bitmap, BitmapFormat, BitmapHandle, BitmapSize, BitmapSource, PixelRegion,
};
use ruffle_render::commands::{CommandHandler, CommandList};
use ruffle_render::matrix::Matrix;
use ruffle_render::quality::StageQuality;
use ruffle_render::shape_utils::{DistilledShape, DrawCommand, DrawPath, FillRule};
use ruffle_render::transform::Transform;
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use ruffle_render_wgpu::target::TextureTarget;
use std::borrow::Cow;
use std::cell::RefCell;
use swf::{
    Color, ColorTransform, FillStyle, Fixed8, Fixed16, Gradient, GradientInterpolation,
    GradientRecord, GradientSpread, LineCapStyle, LineJoinStyle, LineStyle, Point, Rectangle,
    Twips,
};

const SIZE: u32 = 96;

struct NoBitmaps;

impl BitmapSource for NoBitmaps {
    fn bitmap_size(&self, _id: u16) -> Option<BitmapSize> {
        None
    }

    fn bitmap_handle(&self, _id: u16, _renderer: &mut dyn RenderBackend) -> Option<BitmapHandle> {
        None
    }
}

fn point(x: f64, y: f64) -> Point<Twips> {
    Point::new(Twips::from_pixels(x), Twips::from_pixels(y))
}

fn polygon(points: &[(f64, f64)]) -> Vec<DrawCommand> {
    let mut commands = vec![DrawCommand::MoveTo(point(points[0].0, points[0].1))];
    for &(x, y) in &points[1..] {
        commands.push(DrawCommand::LineTo(point(x, y)));
    }
    commands.push(DrawCommand::LineTo(point(points[0].0, points[0].1)));
    commands
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<DrawCommand> {
    polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
}

fn circle(cx: f64, cy: f64, r: f64) -> Vec<DrawCommand> {
    let steps = 8;
    let mut commands = vec![DrawCommand::MoveTo(point(cx + r, cy))];
    let half = std::f64::consts::PI / steps as f64;
    let control_radius = r / half.cos();
    for i in 0..steps {
        let mid = (2 * i + 1) as f64 * half;
        let end = (2 * i + 2) as f64 * half;
        commands.push(DrawCommand::QuadraticCurveTo {
            control: point(
                cx + control_radius * mid.cos(),
                cy + control_radius * mid.sin(),
            ),
            anchor: point(cx + r * end.cos(), cy + r * end.sin()),
        });
    }
    commands
}

fn star(cx: f64, cy: f64, r: f64) -> Vec<DrawCommand> {
    let points: Vec<_> = (0..5)
        .map(|i| {
            let angle = -std::f64::consts::FRAC_PI_2 + i as f64 * 4.0 * std::f64::consts::PI / 5.0;
            (cx + r * angle.cos(), cy + r * angle.sin())
        })
        .collect();
    polygon(&points)
}

fn fill(style: FillStyle, commands: Vec<DrawCommand>, winding_rule: FillRule) -> DrawPath<'static> {
    DrawPath::Fill {
        style: Cow::Owned(style),
        commands,
        winding_rule,
    }
}

fn stroke(style: LineStyle, commands: Vec<DrawCommand>, is_closed: bool) -> DrawPath<'static> {
    DrawPath::Stroke {
        style: Cow::Owned(style),
        is_closed,
        commands,
    }
}

fn gradient_box(x: f64, y: f64, w: f64, h: f64, angle: f32) -> swf::Matrix {
    let sx = (w / 1638.4) as f32;
    let sy = (h / 1638.4) as f32;
    let (sin, cos) = angle.sin_cos();
    swf::Matrix {
        a: Fixed16::from_f32(cos * sx),
        b: Fixed16::from_f32(sin * sx),
        c: Fixed16::from_f32(-sin * sy),
        d: Fixed16::from_f32(cos * sy),
        tx: Twips::from_pixels(x + w / 2.0),
        ty: Twips::from_pixels(y + h / 2.0),
    }
}

fn gradient(
    matrix: swf::Matrix,
    spread: GradientSpread,
    interpolation: GradientInterpolation,
    records: &[(u8, Color)],
) -> Gradient {
    Gradient {
        matrix,
        spread,
        interpolation,
        records: records
            .iter()
            .map(|&(ratio, color)| GradientRecord { ratio, color })
            .collect(),
    }
}

fn shape(id: u16, paths: Vec<DrawPath<'static>>) -> DistilledShape<'static> {
    let bounds = Rectangle {
        x_min: Twips::ZERO,
        y_min: Twips::ZERO,
        x_max: Twips::from_pixels(SIZE as f64),
        y_max: Twips::from_pixels(SIZE as f64),
    };
    DistilledShape {
        paths,
        shape_bounds: bounds,
        edge_bounds: bounds,
        id,
    }
}

fn solid_shapes() -> Vec<DistilledShape<'static>> {
    vec![
        shape(
            1,
            vec![
                fill(
                    FillStyle::Color(Color::from_rgba(0xFFE0_2010)),
                    rect(10.3, 12.7, 41.6, 27.45),
                    FillRule::NonZero,
                ),
                fill(
                    FillStyle::Color(Color::from_rgba(0x8020_60F0)),
                    circle(44.2, 41.9, 23.35),
                    FillRule::NonZero,
                ),
                fill(
                    FillStyle::Color(Color::from_rgba(0x4010_D020)),
                    circle(30.0, 60.0, 15.0),
                    FillRule::NonZero,
                ),
            ],
        ),
        shape(
            2,
            vec![
                fill(
                    FillStyle::Color(Color::from_rgba(0xC0F0_C000)),
                    star(48.0, 48.0, 40.0),
                    FillRule::EvenOdd,
                ),
                fill(
                    FillStyle::Color(Color::from_rgba(0x9900_80FF)),
                    star(30.0, 30.0, 25.0),
                    FillRule::NonZero,
                ),
            ],
        ),
    ]
}

fn stroke_shapes() -> Vec<DistilledShape<'static>> {
    let path = vec![
        DrawCommand::MoveTo(point(8.0, 80.0)),
        DrawCommand::LineTo(point(30.0, 12.0)),
        DrawCommand::QuadraticCurveTo {
            control: point(60.0, 90.0),
            anchor: point(88.0, 20.0),
        },
        DrawCommand::LineTo(point(40.0, 40.0)),
    ];
    vec![shape(
        3,
        vec![
            stroke(
                LineStyle::new()
                    .with_width(Twips::from_pixels(9.5))
                    .with_color(Color::from_rgba(0x9910_20E0))
                    .with_start_cap(LineCapStyle::Round)
                    .with_end_cap(LineCapStyle::Square)
                    .with_join_style(LineJoinStyle::Round),
                path,
                false,
            ),
            stroke(
                LineStyle::new()
                    .with_width(Twips::from_pixels(3.0))
                    .with_color(Color::from_rgba(0xFF20_E040))
                    .with_join_style(LineJoinStyle::Miter(Fixed8::from_f32(3.0))),
                star(50.0, 50.0, 30.0),
                true,
            ),
            stroke(
                LineStyle::new()
                    .with_width(Twips::ZERO)
                    .with_color(Color::from_rgba(0xFF00_0000)),
                circle(48.0, 48.0, 44.0),
                true,
            ),
        ],
    )]
}

fn gradient_shapes() -> Vec<DistilledShape<'static>> {
    let stops = [
        (0, Color::from_rgba(0xFFFF_0000)),
        (90, Color::from_rgba(0x8000_FF00)),
        (91, Color::from_rgba(0xFF00_00FF)),
        (255, Color::from_rgba(0x00FF_FFFF)),
    ];
    vec![
        shape(
            4,
            vec![
                fill(
                    FillStyle::LinearGradient(gradient(
                        gradient_box(4.0, 4.0, 60.0, 40.0, 0.4),
                        GradientSpread::Pad,
                        GradientInterpolation::Rgb,
                        &stops,
                    )),
                    rect(2.0, 2.0, 70.0, 45.0),
                    FillRule::NonZero,
                ),
                fill(
                    FillStyle::LinearGradient(gradient(
                        gradient_box(50.0, 10.0, 20.0, 20.0, -0.7),
                        GradientSpread::Repeat,
                        GradientInterpolation::LinearRgb,
                        &stops,
                    )),
                    rect(40.0, 5.0, 52.0, 40.0),
                    FillRule::NonZero,
                ),
            ],
        ),
        shape(
            5,
            vec![
                fill(
                    FillStyle::RadialGradient(gradient(
                        gradient_box(10.0, 45.0, 30.0, 30.0, 0.0),
                        GradientSpread::Reflect,
                        GradientInterpolation::Rgb,
                        &stops,
                    )),
                    circle(25.0, 70.0, 22.0),
                    FillRule::NonZero,
                ),
                fill(
                    FillStyle::FocalGradient {
                        gradient: gradient(
                            gradient_box(50.0, 45.0, 44.0, 44.0, 0.3),
                            GradientSpread::Pad,
                            GradientInterpolation::LinearRgb,
                            &[
                                (0, Color::from_rgba(0xFFFF_FFFF)),
                                (128, Color::from_rgba(0xC0F0_8020)),
                                (255, Color::from_rgba(0x4020_2080)),
                            ],
                        ),
                        focal_point: Fixed8::from_f32(0.6),
                    },
                    circle(72.0, 67.0, 22.0),
                    FillRule::NonZero,
                ),
            ],
        ),
    ]
}

fn background(kind: u8) -> Vec<u8> {
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = ((y * SIZE + x) * 4) as usize;
            let color = match kind {
                0 => [0, 0, 0, 0],
                1 => [(x * 2) as u8, (y * 2) as u8, 128, 255],
                _ => {
                    let a = ((x + y) * 255 / (2 * SIZE)) as u8;
                    let r = ((x * 3) as u8).min(a);
                    let b = ((y * 5 % 256) as u8).min(a);
                    [r, a / 2, b, a]
                }
            };
            pixels[i..i + 4].copy_from_slice(&color);
        }
    }
    pixels
}

fn transforms() -> Vec<Transform> {
    let mut rotated = Matrix::create_box_with_rotation(
        0.8,
        1.1,
        0.5,
        Twips::from_pixels(30.25),
        Twips::from_pixels(-12.6),
    );
    rotated.c += 0.15;
    let mut tinted = ColorTransform::multiply_from(Color::from_rgba(0xC080_C0FF));
    tinted.r_add = 30;
    tinted.b_add = -40;
    tinted.a_add = -20;
    vec![
        Transform::default(),
        Transform {
            matrix: Matrix::translate(Twips::new(7), Twips::new(13)),
            ..Default::default()
        },
        Transform {
            matrix: rotated,
            color_transform: tinted,
            ..Default::default()
        },
        Transform {
            matrix: Matrix::create_box(
                0.37,
                0.41,
                Twips::from_pixels(50.1),
                Twips::from_pixels(3.3),
            ),
            ..Default::default()
        },
    ]
}

fn render_gpu(
    renderer: &mut WgpuRenderBackend<TextureTarget>,
    initial: &[u8],
    commands: CommandList,
    quality: StageQuality,
) -> Vec<u8> {
    let handle = renderer
        .register_bitmap(Bitmap::new(
            SIZE,
            SIZE,
            BitmapFormat::Rgba,
            initial.to_vec(),
        ))
        .expect("bitmap registration");
    let region = PixelRegion::for_whole_size(SIZE, SIZE);
    let sync = renderer
        .render_offscreen(handle, commands, quality, region)
        .expect("offscreen rendering");
    let result = RefCell::new(vec![0u8; initial.len()]);
    renderer
        .resolve_sync_handle(
            sync,
            Box::new(|buffer, row_bytes| {
                let mut out = result.borrow_mut();
                for y in 0..SIZE as usize {
                    let row = SIZE as usize * 4;
                    out[y * row..(y + 1) * row]
                        .copy_from_slice(&buffer[y * row_bytes as usize..][..row]);
                }
            }),
        )
        .expect("readback");
    result.into_inner()
}

struct Difference {
    max: u8,
    above_one: usize,
    coverage_mismatch: usize,
}

fn compare(gpu: &[u8], cpu: &[u8]) -> Difference {
    let mut max = 0;
    let mut above_one = 0;
    let mut coverage_mismatch = 0;
    for (g, c) in gpu.as_chunks::<4>().0.iter().zip(cpu.as_chunks::<4>().0) {
        let diff = g
            .iter()
            .zip(c)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        max = max.max(diff);
        if diff > 1 {
            above_one += 1;
        }
        if (g[3] == 0 && c[3] > 1) || (c[3] == 0 && g[3] > 1) {
            coverage_mismatch += 1;
        }
    }
    Difference {
        max,
        above_one,
        coverage_mismatch,
    }
}

fn run_scene(name: &str, shapes: Vec<DistilledShape<'static>>, max_diff: u8, per_mille: usize) {
    let mut renderer = match WgpuRenderBackend::for_offscreen(
        (SIZE, SIZE),
        wgpu::Backends::all(),
        Default::default(),
    ) {
        Ok(renderer) => renderer,
        Err(e) => {
            eprintln!("Skipping {name}: no wgpu adapter ({e})");
            return;
        }
    };
    let handles: Vec<ShapeHandle> = shapes
        .into_iter()
        .map(|shape| renderer.register_shape(shape, &NoBitmaps))
        .collect();

    let qualities = [
        StageQuality::Low,
        StageQuality::Medium,
        StageQuality::High,
        StageQuality::High8x8,
        StageQuality::High16x16,
    ];
    let mut total_pixels = 0;
    let mut total_above_one = 0;
    for quality in qualities {
        for kind in 0..3 {
            for transform in transforms() {
                let mut commands = CommandList::new();
                for handle in &handles {
                    commands.render_shape(handle.clone(), transform.clone());
                }
                let initial = background(kind);
                let mut cpu = initial.clone();
                let region = renderer
                    .render_offscreen_cpu(&commands, quality, SIZE, SIZE, &mut cpu)
                    .unwrap_or_else(|| panic!("{name}: CPU path refused {quality:?}"));
                let gpu = render_gpu(&mut renderer, &initial, commands, quality);
                for y in 0..SIZE {
                    for x in 0..SIZE {
                        let inside = x >= region.x_min
                            && x < region.x_max
                            && y >= region.y_min
                            && y < region.y_max;
                        if !inside {
                            let i = ((y * SIZE + x) * 4) as usize;
                            assert_eq!(
                                gpu[i..i + 4],
                                initial[i..i + 4],
                                "{name}: GPU changed ({x}, {y}) outside of the CPU region"
                            );
                        }
                    }
                }
                let diff = compare(&gpu, &cpu);
                assert_eq!(
                    diff.coverage_mismatch, 0,
                    "{name} {quality:?} bg{kind}: transparent coverage differs"
                );
                assert!(
                    diff.max <= max_diff,
                    "{name} {quality:?} bg{kind}: difference {} too large",
                    diff.max
                );
                total_pixels += (SIZE * SIZE) as usize;
                total_above_one += diff.above_one;
            }
        }
    }
    assert!(
        total_above_one * 1000 <= total_pixels * per_mille,
        "{name}: {total_above_one} of {total_pixels} pixels differ by more than one step"
    );
}

#[test]
fn cpu_offscreen_matches_gpu_solid_fills() {
    run_scene("solid", solid_shapes(), 2, 1);
}

#[test]
fn cpu_offscreen_matches_gpu_strokes() {
    run_scene("strokes", stroke_shapes(), 2, 1);
}

#[test]
fn cpu_offscreen_matches_gpu_gradients() {
    run_scene("gradients", gradient_shapes(), 8, 5);
}

#[test]
fn cpu_offscreen_refuses_unsupported_commands() {
    let mut renderer = match WgpuRenderBackend::for_offscreen(
        (SIZE, SIZE),
        wgpu::Backends::all(),
        Default::default(),
    ) {
        Ok(renderer) => renderer,
        Err(e) => {
            eprintln!("Skipping: no wgpu adapter ({e})");
            return;
        }
    };
    let handle = renderer.register_shape(solid_shapes().remove(0), &NoBitmaps);
    let initial = background(2);

    let mut with_rect = CommandList::new();
    with_rect.render_shape(handle.clone(), Transform::default());
    with_rect.draw_rect(Color::from_rgba(0xFF00_0000), Matrix::IDENTITY);

    let mut with_mask = CommandList::new();
    with_mask.push_mask();
    with_mask.render_shape(handle.clone(), Transform::default());
    with_mask.activate_mask();
    with_mask.render_shape(handle.clone(), Transform::default());
    with_mask.deactivate_mask();
    with_mask.render_shape(handle.clone(), Transform::default());
    with_mask.pop_mask();

    let mut with_depth = CommandList::new();
    with_depth.render_shape(
        handle,
        Transform {
            tz: 1.0,
            ..Default::default()
        },
    );

    for commands in [with_rect, with_mask, with_depth] {
        let mut pixels = initial.clone();
        assert!(
            renderer
                .render_offscreen_cpu(&commands, StageQuality::High, SIZE, SIZE, &mut pixels)
                .is_none()
        );
        assert_eq!(pixels, initial);
    }
}

#[test]
fn cpu_offscreen_takes_large_draws_only_after_readbacks() {
    let mut renderer = match WgpuRenderBackend::for_offscreen(
        (SIZE, SIZE),
        wgpu::Backends::all(),
        Default::default(),
    ) {
        Ok(renderer) => renderer,
        Err(e) => {
            eprintln!("Skipping: no wgpu adapter ({e})");
            return;
        }
    };
    let large = 400;
    let handle = renderer.register_shape(
        shape(
            9,
            vec![fill(
                FillStyle::Color(Color::from_rgba(0x80FF_0000)),
                rect(0.5, 0.5, 399.0, 399.0),
                FillRule::NonZero,
            )],
        ),
        &NoBitmaps,
    );
    let mut commands = CommandList::new();
    commands.render_shape(handle, Transform::default());
    let mut pixels = vec![0u8; (large * large * 4) as usize];

    assert!(
        renderer
            .render_offscreen_cpu(&commands, StageQuality::High, large, large, &mut pixels)
            .is_none()
    );

    let initial = background(0);
    let mut small = CommandList::new();
    small.draw_rect(Color::from_rgba(0xFF00_FF00), Matrix::IDENTITY);
    render_gpu(&mut renderer, &initial, small, StageQuality::High);

    let region = renderer
        .render_offscreen_cpu(&commands, StageQuality::High, large, large, &mut pixels)
        .expect("large draw after a readback");
    assert_eq!(region.width(), large);
    assert_eq!(region.height(), large);
}
