use crate::bitmap::bitmap_data::{BitmapData, BitmapRawData, Color};
use crate::context::UpdateContext;
use ruffle_render::bitmap::PixelRegion;
use ruffle_render::matrix::Matrix;
use swf::{ColorTransform, Rectangle, Twips};

const MAX_PIXELS: u64 = 1 << 17;
const MAX_PIXELS_TRANSLATED: u64 = 1 << 20;
const MAX_READBACK_SOURCE_PIXELS: u64 = 1 << 15;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CpuBlend {
    Normal,
    Add,
    Multiply,
    Screen,
}

impl CpuBlend {
    #[inline(always)]
    fn apply(self, under: Color, color: Color) -> Color {
        match self {
            CpuBlend::Normal => under.blend_over(&color),
            CpuBlend::Add => {
                let inv_sa = 256 - color.alpha() as u16;
                Color::rgba(
                    under.red().saturating_add(color.red()),
                    under.green().saturating_add(color.green()),
                    under.blue().saturating_add(color.blue()),
                    color.alpha() + ((under.alpha() as u16 * inv_sa) >> 8) as u8,
                )
            }
            CpuBlend::Multiply => {
                let (sa, da) = (color.alpha() as u32, under.alpha() as u32);
                let multiply = |s: u8, d: u8| {
                    let (s, d) = (s as u32, d as u32);
                    div_255(s * (255 - da) + d * (255 - sa) + s * d)
                };
                Color::rgba(
                    multiply(color.red(), under.red()),
                    multiply(color.green(), under.green()),
                    multiply(color.blue(), under.blue()),
                    div_255(sa * 255 + da * (255 - sa)),
                )
            }
            CpuBlend::Screen => {
                let screen = |s: u8, d: u8| {
                    let (s, d) = (s as u32, d as u32);
                    div_255(s * 255 + d * (255 - s))
                };
                Color::rgba(
                    screen(color.red(), under.red()),
                    screen(color.green(), under.green()),
                    screen(color.blue(), under.blue()),
                    screen(color.alpha(), under.alpha()),
                )
            }
        }
    }
}

#[expect(clippy::too_many_arguments)]
pub fn draw_transformed_on_cpu<'gc>(
    context: &mut UpdateContext<'gc>,
    source: BitmapData<'gc>,
    target: BitmapData<'gc>,
    matrix: Matrix,
    color_transform: &ColorTransform,
    blend: CpuBlend,
    smoothing: bool,
    clip_rect: Option<Rectangle<Twips>>,
) -> bool {
    if source.ptr_eq(target) {
        return false;
    }
    let (sw, sh) = (source.width(), source.height());
    let (tw, th) = (target.width(), target.height());
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return false;
    }

    let a = matrix.a as f64;
    let b = matrix.b as f64;
    let c = matrix.c as f64;
    let d = matrix.d as f64;
    let tx = matrix.tx.to_pixels();
    let ty = matrix.ty.to_pixels();
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < 1e-9 {
        return false;
    }

    let corners = [
        (0.0, 0.0),
        (sw as f64, 0.0),
        (0.0, sh as f64),
        (sw as f64, sh as f64),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (u, v) in corners {
        let x = a * u + c * v + tx;
        let y = b * u + d * v + ty;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
        return false;
    }

    let mut x0 = min_x.floor().max(0.0);
    let mut y0 = min_y.floor().max(0.0);
    let mut x1 = max_x.ceil().min(tw as f64);
    let mut y1 = max_y.ceil().min(th as f64);
    if let Some(clip) = clip_rect {
        x0 = x0.max(clip.x_min.to_pixels().floor());
        y0 = y0.max(clip.y_min.to_pixels().floor());
        x1 = x1.min(clip.x_max.to_pixels().ceil());
        y1 = y1.min(clip.y_max.to_pixels().ceil());
    }
    if x1 <= x0 || y1 <= y0 {
        return true;
    }
    let region = PixelRegion::for_region(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    let has_color_transform = *color_transform != ColorTransform::default();
    let translated = (a, b, c, d) == (1.0, 0.0, 0.0, 1.0)
        && tx.fract() == 0.0
        && ty.fract() == 0.0
        && !has_color_transform;
    let max_pixels = if translated {
        MAX_PIXELS_TRANSLATED
    } else {
        MAX_PIXELS
    };
    if region.width() as u64 * region.height() as u64 > max_pixels {
        return false;
    }

    let whole_source = PixelRegion::for_whole_size(sw, sh);
    let source_needs_readback = !source.can_read(whole_source);
    if (source_needs_readback && sw as u64 * sh as u64 > MAX_READBACK_SOURCE_PIXELS)
        || !target.can_read(PixelRegion::for_whole_size(tw, th))
    {
        return false;
    }

    let source_transparent = source.transparency();
    let mut dest = target.sync(context.renderer).borrow_mut(context.gc());
    let source = source.read_area(whole_source, context.renderer);
    let opaque = !dest.transparency();

    if translated {
        let offset = (tx as i64, ty as i64);
        match blend {
            CpuBlend::Normal => blend_rows(&mut dest, &source, region, offset, |under, color| {
                CpuBlend::Normal.apply(under, color)
            }),
            CpuBlend::Add => blend_rows(&mut dest, &source, region, offset, |under, color| {
                CpuBlend::Add.apply(under, color)
            }),
            CpuBlend::Multiply => blend_rows(&mut dest, &source, region, offset, |under, color| {
                CpuBlend::Multiply.apply(under, color)
            }),
            CpuBlend::Screen => blend_rows(&mut dest, &source, region, offset, |under, color| {
                CpuBlend::Screen.apply(under, color)
            }),
        }
        dest.set_cpu_dirty(context.gc(), region);
        return true;
    }

    let target_width = dest.width() as usize;
    let draw = TransformedDraw {
        source: source.raw_pixels(),
        source_width: sw,
        source_height: sh,
        source_transparent,
        inverse: [d / det, -c / det, -b / det, a / det],
        tx,
        ty,
        color_transform: has_color_transform.then_some(color_transform),
        smoothing,
        region,
        target_width,
        target_opaque: opaque,
    };
    let pixels = dest.raw_pixels_mut();
    match blend {
        CpuBlend::Normal => draw.run(pixels, |under, color| CpuBlend::Normal.apply(under, color)),
        CpuBlend::Add => draw.run(pixels, |under, color| CpuBlend::Add.apply(under, color)),
        CpuBlend::Multiply => draw.run(pixels, |under, color| {
            CpuBlend::Multiply.apply(under, color)
        }),
        CpuBlend::Screen => draw.run(pixels, |under, color| CpuBlend::Screen.apply(under, color)),
    }

    dest.set_cpu_dirty(context.gc(), region);
    true
}

struct TransformedDraw<'a> {
    source: &'a [Color],
    source_width: u32,
    source_height: u32,
    source_transparent: bool,
    inverse: [f64; 4],
    tx: f64,
    ty: f64,
    color_transform: Option<&'a ColorTransform>,
    smoothing: bool,
    region: PixelRegion,
    target_width: usize,
    target_opaque: bool,
}

impl TransformedDraw<'_> {
    fn run(&self, target: &mut [Color], apply: impl Fn(Color, Color) -> Color) {
        let [ia, ic, ib, id] = self.inverse;
        let (sw, sh) = (self.source_width, self.source_height);
        let (max_u, max_v) = (sw as f64, sh as f64);
        let region = self.region;
        let target_alpha = if self.target_opaque { 255 } else { 0 };
        let skip_transparent =
            self.source_transparent && self.finish(Color::default()) == Color::default();

        for y in region.y_min..region.y_max {
            let py = y as f64 + 0.5 - self.ty;
            let (row_u, row_v) = (ic * py, id * py);
            let position = |x: u32| {
                let px = x as f64 + 0.5 - self.tx;
                (ia * px + row_u, ib * px + row_v)
            };
            let mut span = (region.x_min, region.x_max);
            clip_span(&mut span, |x| position(x).0, max_u, ia, ic);
            clip_span(&mut span, |x| position(x).1, max_v, ib, id);
            if span.0 >= span.1 {
                continue;
            }

            let row = y as usize * self.target_width;
            let target = &mut target[row + span.0 as usize..row + span.1 as usize];
            for (x, pixel) in (span.0..span.1).zip(target) {
                let (u, v) = position(x);
                let color = if self.smoothing {
                    sample_bilinear(self.source, u, v, sw, sh)
                } else {
                    let (x, y) = ((u as u32).min(sw - 1), (v as u32).min(sh - 1));
                    self.source[(x + y * sw) as usize]
                };
                if skip_transparent && color.is_transparent_black() {
                    *pixel = pixel.with_alpha(pixel.alpha() | target_alpha);
                    continue;
                }
                let out = apply(*pixel, self.finish(color));
                *pixel = out.with_alpha(out.alpha() | target_alpha);
            }
        }
    }

    #[inline(always)]
    fn finish(&self, mut color: Color) -> Color {
        if !self.source_transparent {
            color = color.with_alpha(255);
        }
        if let Some(color_transform) = self.color_transform {
            color = Color::from(color_transform * swf::Color::from(color.to_un_multiplied_alpha()))
                .to_premultiplied_alpha(true);
        }
        color
    }
}

fn clip_span(span: &mut (u32, u32), position: impl Fn(u32) -> f64, max: f64, dx: f64, dy: f64) {
    let partition = |(mut low, mut high): (u32, u32), pred: &dyn Fn(u32) -> bool| {
        while low < high {
            let middle = low + (high - low) / 2;
            if pred(middle) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    };
    let above_low = |x| is_above_low(position(x), dx, dy);
    let below_high = |x| is_below_high(position(x), max, dx, dy);
    if dx >= 0.0 {
        span.0 = partition(*span, &|x| !above_low(x));
        span.1 = partition(*span, &below_high);
    } else {
        span.0 = partition(*span, &|x| !below_high(x));
        span.1 = partition(*span, &above_low);
    }
}

fn blend_rows(
    dest: &mut BitmapRawData<'_>,
    source: &BitmapRawData<'_>,
    region: PixelRegion,
    (tx, ty): (i64, i64),
    apply: impl Fn(Color, Color) -> Color,
) {
    let opaque_mask = |transparent: bool| if transparent { 0 } else { 255 };
    let source_alpha = opaque_mask(source.transparency());
    let dest_alpha = opaque_mask(dest.transparency());
    let width = region.width() as usize;
    let (source_width, dest_width) = (source.width() as usize, dest.width() as usize);
    let source_x = (region.x_min as i64 - tx) as usize;
    for y in region.y_min..region.y_max {
        let source_start = (y as i64 - ty) as usize * source_width + source_x;
        let dest_start = y as usize * dest_width + region.x_min as usize;
        let source_row = &source.raw_pixels()[source_start..source_start + width];
        let dest_row = &mut dest.raw_pixels_mut()[dest_start..dest_start + width];
        for (dest, source) in dest_row.iter_mut().zip(source_row) {
            let color = source.with_alpha(source.alpha() | source_alpha);
            let out = apply(*dest, color);
            *dest = out.with_alpha(out.alpha() | dest_alpha);
        }
    }
}

#[inline(always)]
fn div_255(value: u32) -> u8 {
    ((value + 127) / 255).min(255) as u8
}

const EDGE_EPSILON: f64 = 1e-9;

fn is_above_low(t: f64, dx: f64, dy: f64) -> bool {
    if t.abs() < EDGE_EPSILON {
        dx > 0.0 || (dx == 0.0 && dy > 0.0)
    } else {
        t > 0.0
    }
}

fn is_below_high(t: f64, max: f64, dx: f64, dy: f64) -> bool {
    if (t - max).abs() < EDGE_EPSILON {
        dx < 0.0 || (dx == 0.0 && dy < 0.0)
    } else {
        t < max
    }
}

#[inline(always)]
fn sample_bilinear(source: &[Color], u: f64, v: f64, sw: u32, sh: u32) -> Color {
    let fx = u - 0.5;
    let fy = v - 0.5;
    let x0f = fx.floor();
    let y0f = fy.floor();
    let wx = (fx - x0f) as f32;
    let wy = (fy - y0f) as f32;
    let (x0, y0) = (x0f as i32, y0f as i32);
    let (max_x, max_y) = (sw as i32 - 1, sh as i32 - 1);
    let (xa, xb) = (x0.clamp(0, max_x), (x0 + 1).clamp(0, max_x));
    let (ya, yb) = (y0.clamp(0, max_y), (y0 + 1).clamp(0, max_y));
    let top = &source[ya as usize * sw as usize..][..sw as usize];
    let bottom = &source[yb as usize * sw as usize..][..sw as usize];
    let (c00, c10) = (top[xa as usize], top[xb as usize]);
    let (c01, c11) = (bottom[xa as usize], bottom[xb as usize]);
    if c00 == c10 && c00 == c01 && c00 == c11 {
        let alpha = c00.alpha();
        return Color::rgba(
            c00.red().min(alpha),
            c00.green().min(alpha),
            c00.blue().min(alpha),
            alpha,
        );
    }

    let lanes = |color: Color| {
        [
            color.red() as f32,
            color.green() as f32,
            color.blue() as f32,
            color.alpha() as f32,
        ]
    };
    let (c00, c10, c01, c11) = (lanes(c00), lanes(c10), lanes(c01), lanes(c11));
    let mixed: [i32; 4] = std::array::from_fn(|i| {
        let top = c00[i] + (c10[i] - c00[i]) * wx;
        let bottom = c01[i] + (c11[i] - c01[i]) * wx;
        round_to_i32(top + (bottom - top) * wy)
    });
    let alpha = mixed[3];
    Color::rgba(
        mixed[0].min(alpha) as u8,
        mixed[1].min(alpha) as u8,
        mixed[2].min(alpha) as u8,
        alpha as u8,
    )
}

#[inline(always)]
fn round_to_i32(value: f32) -> i32 {
    let floor = value as i32;
    floor + (value - floor as f32 >= 0.5) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::SmallRng;
    use rand::{RngExt, SeedableRng};

    fn draw_pixel_by_pixel(draw: &TransformedDraw<'_>, target: &mut [Color], blend: CpuBlend) {
        let [ia, ic, ib, id] = draw.inverse;
        let (sw, sh) = (draw.source_width, draw.source_height);
        let texel = |x: f64, y: f64| {
            let x = x.clamp(0.0, (sw - 1) as f64) as u32;
            let y = y.clamp(0.0, (sh - 1) as f64) as u32;
            draw.source[(x + y * sw) as usize]
        };
        for y in draw.region.y_min..draw.region.y_max {
            for x in draw.region.x_min..draw.region.x_max {
                let px = x as f64 + 0.5 - draw.tx;
                let py = y as f64 + 0.5 - draw.ty;
                let u = ia * px + ic * py;
                let v = ib * px + id * py;
                if !(is_above_low(u, ia, ic)
                    && is_below_high(u, sw as f64, ia, ic)
                    && is_above_low(v, ib, id)
                    && is_below_high(v, sh as f64, ib, id))
                {
                    continue;
                }
                let color = if draw.smoothing {
                    let (fx, fy) = (u - 0.5, v - 0.5);
                    let (x0, y0) = (fx.floor(), fy.floor());
                    let (wx, wy) = ((fx - x0) as f32, (fy - y0) as f32);
                    let corners = [
                        texel(x0, y0),
                        texel(x0 + 1.0, y0),
                        texel(x0, y0 + 1.0),
                        texel(x0 + 1.0, y0 + 1.0),
                    ];
                    let mix = |channel: fn(&Color) -> u8| {
                        let [p00, p10, p01, p11] = corners.map(|c| channel(&c) as f32);
                        let top = p00 + (p10 - p00) * wx;
                        let bottom = p01 + (p11 - p01) * wx;
                        (top + (bottom - top) * wy).round().clamp(0.0, 255.0) as u8
                    };
                    let alpha = mix(Color::alpha);
                    Color::rgba(
                        mix(Color::red).min(alpha),
                        mix(Color::green).min(alpha),
                        mix(Color::blue).min(alpha),
                        alpha,
                    )
                } else {
                    texel(u.floor(), v.floor())
                };
                let pixel = &mut target[x as usize + y as usize * draw.target_width];
                let mut out = blend.apply(*pixel, draw.finish(color));
                if draw.target_opaque {
                    out = out.with_alpha(255);
                }
                *pixel = out;
            }
        }
    }

    fn random_color(rng: &mut SmallRng, transparent: bool) -> Color {
        let alpha = match rng.random_range(0..4) {
            _ if !transparent => 255,
            0 | 1 => 0,
            2 => 255,
            _ => rng.random(),
        };
        Color::rgba(rng.random(), rng.random(), rng.random(), alpha).to_premultiplied_alpha(true)
    }

    #[test]
    fn random_draws_match_a_pixel_by_pixel_evaluation() {
        let mut rng = SmallRng::seed_from_u64(3017);
        let blends = [
            CpuBlend::Normal,
            CpuBlend::Add,
            CpuBlend::Multiply,
            CpuBlend::Screen,
        ];
        let transforms = [
            ColorTransform {
                a_multiply: swf::Fixed8::from_f32(0.5),
                ..Default::default()
            },
            ColorTransform {
                a_add: 40,
                r_add: 90,
                ..Default::default()
            },
        ];
        for index in 0..4000 {
            let (sw, sh) = (rng.random_range(1..24), rng.random_range(1..24));
            let source_transparent = index % 5 != 0;
            let mut source: Vec<_> = (0..sw * sh)
                .map(|_| random_color(&mut rng, source_transparent))
                .collect();
            if index % 3 == 0 {
                let color = source[0];
                source
                    .iter_mut()
                    .skip(1)
                    .step_by(2)
                    .for_each(|c| *c = color);
            }
            let angle: f64 = match index % 4 {
                0 => rng.random_range(0..4) as f64 * std::f64::consts::FRAC_PI_2,
                _ => rng.random_range(0.0..std::f64::consts::TAU),
            };
            let scale = if index % 2 == 0 {
                1.0
            } else {
                rng.random_range(0.3..3.0)
            };
            let [a, b] = [angle.cos() * scale, angle.sin() * scale].map(|v| v as f32 as f64);
            let (c, d) = (-b, a);
            let det = a * d - b * c;
            let (tw, th) = (48, 40);
            let draw = TransformedDraw {
                source: &source,
                source_width: sw,
                source_height: sh,
                source_transparent,
                inverse: [d / det, -c / det, -b / det, a / det],
                tx: rng.random_range(-200..1000) as f64 / 20.0,
                ty: rng.random_range(-200..1000) as f64 / 20.0,
                color_transform: transforms.get(index % 7),
                smoothing: index % 6 != 0,
                region: PixelRegion::for_region(1, 2, tw - 3, th - 4),
                target_width: tw as usize,
                target_opaque: index % 11 < 5,
            };
            let mut expected: Vec<_> = (0..tw * th)
                .map(|_| random_color(&mut rng, !draw.target_opaque))
                .collect();
            let mut actual = expected.clone();
            for blend in blends {
                draw_pixel_by_pixel(&draw, &mut expected, blend);
                draw.run(&mut actual, |under, color| blend.apply(under, color));
                assert!(expected == actual, "draw {index} differs");
            }
        }
    }

    #[test]
    fn rounding_matches_f32_round() {
        for bits in (0..=255.0f32.to_bits()).step_by(97) {
            let value = f32::from_bits(bits);
            assert_eq!(round_to_i32(value), value.round() as i32, "{value}");
        }
        let below_half = f32::from_bits(0.5f32.to_bits() - 1);
        assert_eq!(round_to_i32(below_half), 0);
        assert_eq!(round_to_i32(0.5), 1);
    }
}
