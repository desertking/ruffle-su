use crate::filters::Filter;
use swf::{BlurFilter, GlowFilter};

pub const SMALL_CPU_FILTER_COST: u64 = 1 << 15;
pub const LARGE_CPU_FILTER_COST: u64 = 1 << 18;

pub fn cost(filter: &Filter, width: u32, height: u32) -> Option<u64> {
    let passes = match filter {
        Filter::BlurFilter(filter) => filter.num_passes() as u64 * 4,
        Filter::GlowFilter(filter) => filter.num_passes() as u64,
        Filter::DropShadowFilter(filter) => filter.num_passes() as u64,
        _ => return None,
    };
    Some(width as u64 * height as u64 * passes.max(1))
}

pub fn apply(filter: &Filter, source: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let (width, height) = (width as usize, height as usize);
    if width == 0 || height == 0 || source.len() != width * height * 4 {
        return None;
    }
    match filter {
        Filter::BlurFilter(filter) => {
            let mut pixels = source.to_vec();
            blur::<4>(&mut pixels, width, height, filter);
            Some(pixels)
        }
        Filter::GlowFilter(filter) => Some(glow(filter, (0.0, 0.0), source, width, height)),
        Filter::DropShadowFilter(filter) => {
            let distance = filter.distance.to_f32();
            let angle = filter.angle.to_f32();
            let offset = (-(angle.cos() * distance), -(angle.sin() * distance));
            Some(glow(
                &filter.inner_glow_filter(),
                offset,
                source,
                width,
                height,
            ))
        }
        _ => None,
    }
}

struct Kernel {
    reach: usize,
    edge_weight: u32,
    divisor: u32,
}

impl Kernel {
    fn new(size: f32) -> Option<Self> {
        let size = size.min(255.0);
        if size <= 1.0 {
            return None;
        }
        let radius = (size - 1.0) / 2.0;
        let middle = radius.ceil() - 1.0;
        Some(Self {
            reach: middle as usize,
            edge_weight: ((radius - middle) * 255.0).floor() as u32,
            divisor: (size * 255.0).round() as u32,
        })
    }
}

fn blur<const N: usize>(pixels: &mut [u8], width: usize, height: usize, filter: &BlurFilter) {
    let horizontal = Kernel::new(filter.blur_x.to_f32());
    let vertical = Kernel::new(filter.blur_y.to_f32());
    if horizontal.is_none() && vertical.is_none() {
        return;
    }
    let mut line = vec![[0u32; N]; width.max(height)];
    for _ in 0..filter.num_passes() {
        if let Some(kernel) = &horizontal {
            for y in 0..height {
                blur_line(pixels, y * width, 1, &mut line[..width], kernel);
            }
        }
        if let Some(kernel) = &vertical {
            for x in 0..width {
                blur_line(pixels, x, width, &mut line[..height], kernel);
            }
        }
    }
}

fn blur_line<const N: usize>(
    pixels: &mut [u8],
    start: usize,
    stride: usize,
    line: &mut [[u32; N]],
    kernel: &Kernel,
) {
    let mut lit = false;
    for (i, value) in line.iter_mut().enumerate() {
        let at = (start + i * stride) * N;
        for (channel, &byte) in value.iter_mut().zip(&pixels[at..at + N]) {
            *channel = byte as u32;
            lit |= byte != 0;
        }
    }
    if !lit {
        return;
    }
    let last = line.len() - 1;
    let reach = kernel.reach;
    let mut sum = line[0].map(|value| value * (reach as u32 + 1));
    for i in 1..=reach {
        for (total, value) in sum.iter_mut().zip(line[i.min(last)]) {
            *total += value;
        }
    }
    for i in 0..line.len() {
        let before = line[i.saturating_sub(reach + 1)];
        let after = line[(i + reach + 1).min(last)];
        let leaving = line[i.saturating_sub(reach)];
        let at = (start + i * stride) * N;
        let out = &mut pixels[at..at + N];
        for c in 0..N {
            let total = sum[c] * 255 + (before[c] + after[c]) * kernel.edge_weight;
            out[c] = (total / kernel.divisor).min(255) as u8;
            sum[c] = sum[c] + after[c] - leaving[c];
        }
    }
}

fn blurred_index(position: usize, offset: f32, size: usize) -> Option<usize> {
    let position = position as f32 + 0.5 + offset;
    (position >= 0.0 && position <= size as f32).then(|| (position.floor() as usize).min(size - 1))
}

fn glow(
    filter: &GlowFilter,
    offset: (f32, f32),
    source: &[u8],
    width: usize,
    height: usize,
) -> Vec<u8> {
    let mut blurred: Vec<u8> = source.iter().skip(3).step_by(4).copied().collect();
    blur::<1>(&mut blurred, width, height, &filter.inner_blur_filter());

    let strength = filter.strength.to_f32();
    let inner = filter.is_inner();
    let knockout = filter.is_knockout();
    let composite = filter.composite_source();
    let color = [
        filter.color.r as f32,
        filter.color.g as f32,
        filter.color.b as f32,
        255.0,
    ];
    let color_alpha = filter.color.a as f32 / 255.0;
    let mut alphas = [0.0f32; 256];
    for (value, alpha) in alphas.iter_mut().enumerate() {
        let blur = value as f32 / 255.0;
        let blur = if inner { 1.0 - blur } else { blur };
        *alpha = color_alpha * (blur * strength).clamp(0.0, 1.0);
    }

    let columns: Vec<Option<usize>> = (0..width)
        .map(|x| blurred_index(x, offset.0, width))
        .collect();
    let mut out = vec![0u8; source.len()];
    for y in 0..height {
        let row = blurred_index(y, offset.1, height).map(|y| y * width);
        let line = y * width * 4..(y + 1) * width * 4;
        for ((out, source), column) in out[line.clone()]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(source[line].as_chunks::<4>().0)
            .zip(&columns)
        {
            let blur = match (row, column) {
                (Some(row), Some(column)) => blurred[row + column],
                _ => 0,
            };
            let alpha = alphas[blur as usize];
            let source_alpha = source[3] as f32 / 255.0;
            let (glow, keep) = match (inner, knockout, composite) {
                (true, false, true) => (alpha * source_alpha, 1.0 - alpha),
                (true, _, _) => (alpha * source_alpha, 0.0),
                (false, true, _) => (alpha * (1.0 - source_alpha), 0.0),
                (false, false, true) => (alpha * (1.0 - source_alpha), 1.0),
                (false, false, false) => (alpha, 0.0),
            };
            for c in 0..4 {
                out[c] = (color[c] * glow + source[c] as f32 * keep + 0.5) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use swf::{BlurFilterFlags, Color, Fixed8, Fixed16, GlowFilterFlags};

    fn blur_filter(x: f32, y: f32, passes: u8) -> BlurFilter {
        BlurFilter {
            blur_x: Fixed16::from_f32(x),
            blur_y: Fixed16::from_f32(y),
            flags: BlurFilterFlags::from_passes(passes),
        }
    }

    #[test]
    fn blur_keeps_constant_areas() {
        let source = vec![255u8; 9 * 7 * 4];
        for size in [1.0, 2.0, 3.0, 4.5, 6.0, 40.0, 255.0] {
            let filter = Filter::BlurFilter(blur_filter(size, size, 3));
            let result = apply(&filter, &source, 9, 7).expect("supported filter");
            assert!(result.iter().all(|&value| value >= 249), "size {size}");
        }
    }

    #[test]
    fn blur_spreads_a_single_pixel_over_the_kernel() {
        let mut source = vec![0u8; 7 * 4];
        source[3 * 4..4 * 4].copy_from_slice(&[255, 255, 255, 255]);
        let filter = Filter::BlurFilter(blur_filter(3.0, 1.0, 1));
        let result = apply(&filter, &source, 7, 1).expect("supported filter");
        let alpha: Vec<u8> = result.iter().skip(3).step_by(4).copied().collect();
        assert_eq!(alpha, [0, 0, 85, 85, 85, 0, 0]);
    }

    #[test]
    fn outer_glow_surrounds_the_source() {
        let mut source = vec![0u8; 5 * 4];
        source[2 * 4..3 * 4].copy_from_slice(&[10, 20, 30, 255]);
        let filter = Filter::GlowFilter(GlowFilter {
            color: Color::from_rgba(0xFFFF_0000),
            blur_x: Fixed16::from_f32(3.0),
            blur_y: Fixed16::from_f32(1.0),
            strength: Fixed8::from_f32(8.0),
            flags: GlowFilterFlags::from_passes(1) | GlowFilterFlags::COMPOSITE_SOURCE,
        });
        let result = apply(&filter, &source, 5, 1).expect("supported filter");
        assert_eq!(result[..4], [0, 0, 0, 0]);
        assert_eq!(result[4..8], [255, 0, 0, 255]);
        assert_eq!(result[8..12], [10, 20, 30, 255]);
        assert_eq!(result[12..16], [255, 0, 0, 255]);
    }

    #[test]
    fn wrong_buffer_sizes_are_refused() {
        let filter = Filter::BlurFilter(blur_filter(3.0, 3.0, 1));
        assert!(apply(&filter, &[0; 8], 1, 1).is_none());
        assert!(apply(&filter, &[], 0, 0).is_none());
    }
}
