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

    let ia = d / det;
    let ic = -c / det;
    let ib = -b / det;
    let id = a / det;

    for y in region.y_min..region.y_max {
        let py = y as f64 + 0.5 - ty;
        for x in region.x_min..region.x_max {
            let px = x as f64 + 0.5 - tx;
            let u = ia * px + ic * py;
            let v = ib * px + id * py;
            if !(inside(u, sw as f64, ia, ic) && inside(v, sh as f64, ib, id)) {
                continue;
            }
            let mut color = if smoothing {
                sample_bilinear(&source, u, v, sw, sh)
            } else {
                source.get_pixel32_raw((u as u32).min(sw - 1), (v as u32).min(sh - 1))
            };
            if !source_transparent {
                color = color.with_alpha(255);
            }
            if has_color_transform {
                color =
                    Color::from(color_transform * swf::Color::from(color.to_un_multiplied_alpha()))
                        .to_premultiplied_alpha(true);
            }
            let under = dest.get_pixel32_raw(x, y);
            let mut out = blend.apply(under, color);
            if opaque {
                out = out.with_alpha(255);
            }
            dest.set_pixel32_raw(x, y, out);
        }
    }

    dest.set_cpu_dirty(context.gc(), region);
    true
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

fn inside(t: f64, max: f64, dx: f64, dy: f64) -> bool {
    const EPSILON: f64 = 1e-9;
    let includes_low = dx > 0.0 || (dx == 0.0 && dy > 0.0);
    let includes_high = dx < 0.0 || (dx == 0.0 && dy < 0.0);
    let above_low = if t.abs() < EPSILON {
        includes_low
    } else {
        t > 0.0
    };
    let below_high = if (t - max).abs() < EPSILON {
        includes_high
    } else {
        t < max
    };
    above_low && below_high
}

fn sample_bilinear(source: &BitmapRawData<'_>, u: f64, v: f64, sw: u32, sh: u32) -> Color {
    let fx = u - 0.5;
    let fy = v - 0.5;
    let x0f = fx.floor();
    let y0f = fy.floor();
    let wx = (fx - x0f) as f32;
    let wy = (fy - y0f) as f32;
    let clamp_x = |i: f64| i.clamp(0.0, (sw - 1) as f64) as u32;
    let clamp_y = |i: f64| i.clamp(0.0, (sh - 1) as f64) as u32;
    let (xa, xb) = (clamp_x(x0f), clamp_x(x0f + 1.0));
    let (ya, yb) = (clamp_y(y0f), clamp_y(y0f + 1.0));
    let c00 = source.get_pixel32_raw(xa, ya);
    let c10 = source.get_pixel32_raw(xb, ya);
    let c01 = source.get_pixel32_raw(xa, yb);
    let c11 = source.get_pixel32_raw(xb, yb);
    let mix = |p00: u8, p10: u8, p01: u8, p11: u8| {
        let top = p00 as f32 + (p10 as f32 - p00 as f32) * wx;
        let bottom = p01 as f32 + (p11 as f32 - p01 as f32) * wx;
        (top + (bottom - top) * wy).round().clamp(0.0, 255.0) as u8
    };
    let alpha = mix(c00.alpha(), c10.alpha(), c01.alpha(), c11.alpha());
    let channel = |p: u8| p.min(alpha);
    Color::rgba(
        channel(mix(c00.red(), c10.red(), c01.red(), c11.red())),
        channel(mix(c00.green(), c10.green(), c01.green(), c11.green())),
        channel(mix(c00.blue(), c10.blue(), c01.blue(), c11.blue())),
        alpha,
    )
}
