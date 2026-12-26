use ruffle_render::backend::{RenderBackend, ShapeHandle};
use ruffle_render::bitmap::{
    Bitmap, BitmapFormat, BitmapHandle, BitmapSize, BitmapSource, OffscreenBitmap, PixelRegion,
    PixelSnapping, SyncHandle,
};
use ruffle_render::commands::{CommandHandler, CommandList, RenderBlendMode};
use ruffle_render::cpu_filter;
use ruffle_render::filters::Filter;
use ruffle_render::matrix::Matrix;
use ruffle_render::quality::StageQuality;
use ruffle_render::shape_utils::{DistilledShape, DrawCommand, DrawPath, FillRule};
use ruffle_render::transform::Transform;
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use ruffle_render_wgpu::target::TextureTarget;
use std::borrow::Cow;
use std::cell::RefCell;
use swf::{
    BlendMode, BlurFilter, BlurFilterFlags, Color, ColorTransform, DropShadowFilter,
    DropShadowFilterFlags, FillStyle, Fixed8, Fixed16, GlowFilter, GlowFilterFlags, Gradient,
    GradientInterpolation, GradientRecord, GradientSpread, LineCapStyle, LineJoinStyle, LineStyle,
    Point, Rectangle, Twips,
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
    read_back(renderer, sync)
}

fn read_back(
    renderer: &mut WgpuRenderBackend<TextureTarget>,
    sync: Box<dyn SyncHandle>,
) -> Vec<u8> {
    let result = RefCell::new(vec![0u8; (SIZE * SIZE * 4) as usize]);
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

fn check_commands(
    renderer: &mut WgpuRenderBackend<TextureTarget>,
    name: &str,
    commands: CommandList,
    bitmaps: &[OffscreenBitmap<'_>],
    quality: StageQuality,
    kind: u8,
    max_diff: u8,
) -> usize {
    let initial = background(kind);
    let mut cpu = initial.clone();
    let region = renderer
        .render_offscreen_cpu(&commands, bitmaps, quality, SIZE, SIZE, &mut cpu)
        .unwrap_or_else(|| panic!("{name}: CPU path refused {quality:?}"));
    let gpu = render_gpu(renderer, &initial, commands, quality);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let inside =
                x >= region.x_min && x < region.x_max && y >= region.y_min && y < region.y_max;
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
    diff.above_one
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
                total_above_one +=
                    check_commands(&mut renderer, name, commands, &[], quality, kind, max_diff);
                total_pixels += (SIZE * SIZE) as usize;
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

    let bitmap = renderer
        .register_bitmap(Bitmap::new(SIZE, SIZE, BitmapFormat::Rgba, initial.clone()))
        .expect("bitmap registration");
    let mut with_unknown_bitmap = CommandList::new();
    with_unknown_bitmap.render_bitmap(
        bitmap,
        Transform::default(),
        false,
        PixelSnapping::Never,
        PixelRegion::for_whole_size(SIZE, SIZE),
    );

    let mut with_line = CommandList::new();
    with_line.render_shape(handle.clone(), Transform::default());
    with_line.draw_line(Color::from_rgba(0xFF00_0000), Matrix::IDENTITY);

    let mut with_depth = CommandList::new();
    with_depth.render_shape(
        handle,
        Transform {
            tz: 1.0,
            ..Default::default()
        },
    );

    for commands in [with_unknown_bitmap, with_line, with_depth] {
        let mut pixels = initial.clone();
        assert!(
            renderer
                .render_offscreen_cpu(&commands, &[], StageQuality::High, SIZE, SIZE, &mut pixels)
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
            .render_offscreen_cpu(
                &commands,
                &[],
                StageQuality::High,
                large,
                large,
                &mut pixels
            )
            .is_none()
    );

    let initial = background(0);
    let mut small = CommandList::new();
    small.draw_rect(Color::from_rgba(0xFF00_FF00), Matrix::IDENTITY);
    render_gpu(&mut renderer, &initial, small, StageQuality::High);

    let region = renderer
        .render_offscreen_cpu(
            &commands,
            &[],
            StageQuality::High,
            large,
            large,
            &mut pixels,
        )
        .expect("large draw after a readback");
    assert_eq!(region.width(), large);
    assert_eq!(region.height(), large);
}

fn scene_renderer(name: &str) -> Option<WgpuRenderBackend<TextureTarget>> {
    WgpuRenderBackend::for_offscreen((SIZE, SIZE), wgpu::Backends::all(), Default::default())
        .inspect_err(|e| eprintln!("Skipping {name}: no wgpu adapter ({e})"))
        .ok()
}

fn scaled(x: f32, y: f32, tx: f64, ty: f64) -> Matrix {
    Matrix {
        a: x,
        d: y,
        tx: Twips::from_pixels(tx),
        ty: Twips::from_pixels(ty),
        ..Matrix::IDENTITY
    }
}

#[test]
fn cpu_offscreen_matches_gpu_masks_and_rects() {
    let Some(mut renderer) = scene_renderer("masks") else {
        return;
    };
    let content = renderer.register_shape(gradient_shapes().remove(0), &NoBitmaps);
    let mask = renderer.register_shape(
        shape(
            20,
            vec![
                fill(
                    FillStyle::Color(Color::from_rgba(0x4000_0000)),
                    star(48.0, 48.0, 40.0),
                    FillRule::NonZero,
                ),
                stroke(
                    LineStyle::new()
                        .with_width(Twips::from_pixels(6.0))
                        .with_color(Color::from_rgba(0xFF00_0000)),
                    circle(48.0, 48.0, 44.0),
                    true,
                ),
            ],
        ),
        &NoBitmaps,
    );
    for quality in [StageQuality::Low, StageQuality::High] {
        for kind in 0..3 {
            for transform in transforms() {
                let clip = scaled(40.5, 60.25, 30.0, 12.3);
                let color = Color::from_rgba(0x9040_C080);
                let mut commands = CommandList::new();
                commands.push_mask();
                commands.draw_rect(Color::BLACK, clip);
                commands.activate_mask();
                commands.render_shape(content.clone(), transform.clone());
                commands.push_mask();
                commands.render_shape(mask.clone(), Transform::default());
                commands.render_shape(mask.clone(), transform.clone());
                commands.activate_mask();
                commands.draw_rect(color, scaled(90.0, 50.0, 2.0, 20.0));
                commands.deactivate_mask();
                commands.render_shape(mask.clone(), Transform::default());
                commands.render_shape(mask.clone(), transform);
                commands.pop_mask();
                commands.draw_rect(color, scaled(10.0, 10.0, 25.0, 40.0));
                commands.deactivate_mask();
                commands.draw_rect(Color::BLACK, clip);
                commands.pop_mask();
                commands.draw_rect(color, scaled(8.5, 9.5, 80.0, 80.0));
                check_commands(&mut renderer, "masks", commands, &[], quality, kind, 8);
            }
        }
    }
}

#[test]
fn cpu_offscreen_empty_mask_hides_everything() {
    let Some(mut renderer) = scene_renderer("empty mask") else {
        return;
    };
    let mut commands = CommandList::new();
    commands.push_mask();
    commands.activate_mask();
    commands.draw_rect(Color::BLACK, scaled(50.0, 50.0, 10.0, 10.0));
    commands.deactivate_mask();
    commands.pop_mask();
    check_commands(
        &mut renderer,
        "empty mask",
        commands,
        &[],
        StageQuality::High,
        1,
        0,
    );
}

fn test_bitmap(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let alpha = [255, 255, 128, 40, 0][((x / 3 + y / 2) % 5) as usize];
            for value in [x * 9 % 256, y * 14 % 256, (x * y) % 256] {
                pixels.push((value * alpha / 255) as u8);
            }
            pixels.push(alpha as u8);
        }
    }
    pixels
}

#[test]
fn cpu_offscreen_matches_gpu_bitmaps() {
    let Some(mut renderer) = scene_renderer("bitmaps") else {
        return;
    };
    let (width, height) = (33, 21);
    let pixels = test_bitmap(width, height);
    let handle = renderer
        .register_bitmap(Bitmap::new(
            width,
            height,
            BitmapFormat::Rgba,
            pixels.clone(),
        ))
        .expect("bitmap registration");
    let bitmaps = [OffscreenBitmap {
        handle: handle.clone(),
        width,
        height,
        rgba: &pixels,
    }];
    let matrices = [
        scaled(1.0, 1.0, 12.0, 8.0),
        scaled(1.0, 1.0, 12.3, 8.6),
        scaled(2.13, 1.71, -9.05, 5.35),
        scaled(-1.37, 0.77, 80.15, 40.15),
        Matrix {
            a: 1.21,
            b: 0.67,
            c: -0.59,
            d: 1.43,
            tx: Twips::from_pixels(30.2),
            ty: Twips::from_pixels(10.7),
        },
    ];
    let tint = ColorTransform {
        r_multiply: Fixed8::from_f32(0.5),
        a_multiply: Fixed8::from_f32(0.7),
        b_add: 60,
        ..Default::default()
    };
    let mut above_one = 0;
    let mut total = 0;
    for quality in [StageQuality::Low, StageQuality::High] {
        for matrix in matrices {
            for color_transform in [ColorTransform::default(), tint] {
                for smoothing in [false, true] {
                    for snapping in [PixelSnapping::Never, PixelSnapping::Always] {
                        let transform = Transform {
                            matrix,
                            color_transform,
                            ..Default::default()
                        };
                        let mut commands = CommandList::new();
                        commands.render_bitmap(
                            handle.clone(),
                            transform,
                            smoothing,
                            snapping,
                            PixelRegion::for_whole_size(width, height),
                        );
                        above_one += check_commands(
                            &mut renderer,
                            &format!("bitmap {matrix:?} smooth={smoothing} {snapping:?}"),
                            commands,
                            &bitmaps,
                            quality,
                            2,
                            4,
                        );
                        total += (SIZE * SIZE) as usize;
                    }
                }
            }
        }
    }
    assert!(above_one * 100 <= total, "{above_one} of {total} differ");
}

fn filter_gpu(
    renderer: &mut WgpuRenderBackend<TextureTarget>,
    source: &[u8],
    filter: Filter,
) -> Vec<u8> {
    let mut register = |pixels: Vec<u8>| {
        renderer
            .register_bitmap(Bitmap::new(SIZE, SIZE, BitmapFormat::Rgba, pixels))
            .expect("bitmap registration")
    };
    let handle = register(source.to_vec());
    let target = register(vec![0; source.len()]);
    let sync = renderer
        .apply_filter(handle, (0, 0), (SIZE, SIZE), target, (0, 0), filter)
        .expect("filter");
    read_back(renderer, sync)
}

#[test]
fn cpu_filters_match_gpu() {
    let Some(mut renderer) = scene_renderer("filters") else {
        return;
    };
    let handle = renderer.register_shape(solid_shapes().remove(0), &NoBitmaps);
    let mut commands = CommandList::new();
    commands.render_shape(handle, Transform::default());
    let source = render_gpu(&mut renderer, &background(0), commands, StageQuality::High);

    let sizes = [
        (1.0, 1.0),
        (2.0, 2.0),
        (3.0, 5.0),
        (4.5, 1.0),
        (6.0, 6.0),
        (10.7, 13.2),
        (40.0, 30.0),
    ];
    for (x, y) in sizes {
        let (blur_x, blur_y) = (Fixed16::from_f32(x), Fixed16::from_f32(y));
        for passes in [1, 2, 3] {
            let mut filters = vec![(
                Filter::BlurFilter(BlurFilter {
                    blur_x,
                    blur_y,
                    flags: BlurFilterFlags::from_passes(passes),
                }),
                3,
            )];
            for strength in [1.0, 3.5] {
                for bits in 0..8 {
                    let mut flags = GlowFilterFlags::from_passes(passes);
                    flags.set(GlowFilterFlags::INNER_GLOW, bits & 1 != 0);
                    flags.set(GlowFilterFlags::KNOCKOUT, bits & 2 != 0);
                    flags.set(GlowFilterFlags::COMPOSITE_SOURCE, bits & 4 != 0);
                    filters.push((
                        Filter::GlowFilter(GlowFilter {
                            color: Color::from_rgba(0xC0FF_8020),
                            blur_x,
                            blur_y,
                            strength: Fixed8::from_f32(strength),
                            flags,
                        }),
                        (3.0 * strength) as u8 + 1,
                    ));
                }
            }
            filters.push((
                Filter::DropShadowFilter(DropShadowFilter {
                    color: Color::from_rgba(0xFF20_4060),
                    blur_x,
                    blur_y,
                    angle: Fixed16::from_f32(0.8),
                    distance: Fixed16::from_f32(5.3),
                    strength: Fixed8::from_f32(1.0),
                    flags: DropShadowFilterFlags::from_passes(passes)
                        | DropShadowFilterFlags::COMPOSITE_SOURCE,
                }),
                4,
            ));
            for (filter, max_diff) in filters {
                let cpu = cpu_filter::apply(&filter, &source, SIZE, SIZE).expect("CPU filter");
                let gpu = filter_gpu(&mut renderer, &source, filter.clone());
                let max = gpu
                    .iter()
                    .zip(&cpu)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                assert!(max <= max_diff, "{filter:?}: difference {max}");
            }
        }
    }
}

#[test]
fn cpu_filters_take_large_sources_only_after_readbacks() {
    let Some(mut renderer) = scene_renderer("filter budget") else {
        return;
    };
    let filter = Filter::BlurFilter(BlurFilter {
        blur_x: Fixed16::from_f32(4.0),
        blur_y: Fixed16::from_f32(4.0),
        flags: BlurFilterFlags::from_passes(1),
    });
    let small = vec![255u8; 32 * 32 * 4];
    let large = vec![255u8; 200 * 200 * 4];
    let huge = vec![255u8; 800 * 450 * 4];
    assert!(renderer.apply_filter_cpu(&filter, &small, 32, 32).is_some());
    assert!(
        renderer
            .apply_filter_cpu(&filter, &large, 200, 200)
            .is_none()
    );
    render_gpu(
        &mut renderer,
        &background(0),
        CommandList::new(),
        StageQuality::High,
    );
    assert!(
        renderer
            .apply_filter_cpu(&filter, &large, 200, 200)
            .is_some()
    );
    assert!(
        renderer
            .apply_filter_cpu(&filter, &huge, 800, 450)
            .is_none()
    );
}

fn blended(content: CommandList, mode: BlendMode, whole_layer: bool) -> CommandList {
    let mut inner = content;
    if whole_layer {
        inner.blend(
            CommandList::new(),
            RenderBlendMode::Builtin(BlendMode::Erase),
        );
    }
    let mut commands = CommandList::new();
    commands.blend(inner, RenderBlendMode::Builtin(mode));
    commands
}

#[test]
fn small_blend_layers_match_whole_layers() {
    let Some(mut renderer) = scene_renderer("small blend layers") else {
        return;
    };
    let gradient = renderer.register_shape(gradient_shapes().remove(0), &NoBitmaps);
    let masker = renderer.register_shape(
        shape(
            30,
            vec![fill(
                FillStyle::Color(Color::BLACK),
                star(48.0, 48.0, 40.0),
                FillRule::NonZero,
            )],
        ),
        &NoBitmaps,
    );
    let color = Color::from_rgba(0x9040_C080);
    let small = |x: f64, y: f64| Transform {
        matrix: scaled(0.3, 0.35, x, y),
        ..Default::default()
    };
    let mut scenes = vec![];
    for (x, y) in [(20.3, 31.7), (-9.5, 4.0), (80.2, 77.4)] {
        let mut scene = CommandList::new();
        scene.render_shape(gradient.clone(), small(x, y));
        scene.draw_rect(color, scaled(12.5, 9.25, x + 3.0, y + 4.5));
        scenes.push(scene);
    }
    let mut masked = CommandList::new();
    masked.push_mask();
    masked.render_shape(masker.clone(), small(40.0, 10.0));
    masked.activate_mask();
    masked.render_shape(gradient.clone(), Transform::default());
    masked.deactivate_mask();
    masked.render_shape(masker, small(40.0, 10.0));
    masked.pop_mask();
    scenes.push(masked);
    let mut nested = CommandList::new();
    nested.render_shape(gradient, small(10.0, 50.0));
    nested.blend(
        scenes[0].clone(),
        RenderBlendMode::Builtin(BlendMode::Overlay),
    );
    scenes.push(nested);
    let mut alpha_mask = CommandList::new();
    alpha_mask.render_alpha_mask(scenes[0].clone(), scenes[4].clone());
    scenes.push(alpha_mask);

    for quality in [StageQuality::Low, StageQuality::High] {
        for (index, scene) in scenes.iter().enumerate() {
            for mode in [
                BlendMode::Layer,
                BlendMode::Multiply,
                BlendMode::Screen,
                BlendMode::Difference,
                BlendMode::Add,
                BlendMode::Subtract,
                BlendMode::Overlay,
                BlendMode::HardLight,
            ] {
                let part = render_gpu(
                    &mut renderer,
                    &background(2),
                    blended(scene.clone(), mode, false),
                    quality,
                );
                let whole = render_gpu(
                    &mut renderer,
                    &background(2),
                    blended(scene.clone(), mode, true),
                    quality,
                );
                let diff = compare(&part, &whole);
                assert!(
                    diff.max <= 8 && diff.above_one <= 4 && diff.coverage_mismatch == 0,
                    "scene {index} {mode:?} {quality:?}: max {}, {} pixels above one",
                    diff.max,
                    diff.above_one
                );
                assert_ne!(part, background(2), "scene {index} {mode:?} is empty");
            }
        }
    }
}
