use crate::bitmap::PixelRegion;
use crate::shape_utils::GradientType;
use crate::tessellator::{DrawType, GRADIENT_LUT_SIZE, Gradient, Mesh};
use crate::transform::Transform;
use std::sync::Arc;
use swf::{GradientInterpolation, GradientSpread};

const SUBPIXEL_BITS: u32 = 8;
const SUBPIXEL: f32 = (1 << SUBPIXEL_BITS) as f32;
const MAX_COORD: f32 = (1 << 24) as f32;
pub const MAX_CPU_MESH_VERTICES: usize = 16384;
pub const SMALL_CPU_RASTER_SAMPLES: u64 = 1 << 18;
pub const LARGE_CPU_RASTER_SAMPLES: u64 = 1 << 20;

const SAMPLES_1: [(i64, i64); 1] = [(128, 128)];
const SAMPLES_2: [(i64, i64); 2] = [(192, 192), (64, 64)];
const SAMPLES_4: [(i64, i64); 4] = [(96, 32), (224, 96), (32, 160), (160, 224)];
const SAMPLES_8: [(i64, i64); 8] = [
    (144, 80),
    (112, 176),
    (208, 144),
    (80, 48),
    (48, 208),
    (16, 112),
    (176, 240),
    (240, 16),
];
const SAMPLES_16: [(i64, i64); 16] = [
    (144, 144),
    (112, 80),
    (80, 160),
    (192, 112),
    (48, 96),
    (160, 208),
    (208, 176),
    (176, 48),
    (96, 224),
    (128, 16),
    (64, 32),
    (32, 192),
    (0, 128),
    (240, 64),
    (224, 240),
    (16, 0),
];

pub fn sample_positions(sample_count: u32) -> Option<&'static [(i64, i64)]> {
    match sample_count {
        1 => Some(&SAMPLES_1),
        2 => Some(&SAMPLES_2),
        4 => Some(&SAMPLES_4),
        8 => Some(&SAMPLES_8),
        16 => Some(&SAMPLES_16),
        _ => None,
    }
}

#[derive(Debug)]
pub struct CpuMesh {
    draws: Vec<CpuDraw>,
}

#[derive(Debug)]
struct CpuDraw {
    paint: CpuPaint,
    positions: Box<[[f32; 2]]>,
    colors: Box<[(u16, [u8; 4])]>,
    indices: Box<[u16]>,
}

impl CpuDraw {
    fn color(&self, vertex: usize) -> [u8; 4] {
        let run = self
            .colors
            .partition_point(|&(start, _)| start as usize <= vertex);
        self.colors[run.saturating_sub(1)].1
    }
}

#[derive(Debug)]
enum CpuPaint {
    Color,
    Gradient {
        matrix: [[f32; 3]; 3],
        gradient: Arc<CpuGradient>,
    },
}

#[derive(Debug)]
struct CpuGradient {
    lut: Box<[u8; GRADIENT_LUT_SIZE * 4]>,
    shape: GradientType,
    repeat: GradientSpread,
    focal_point: f32,
    linear_rgb: bool,
}

impl CpuGradient {
    fn new(gradient: &Gradient) -> Self {
        Self {
            lut: Box::new(gradient.color_lut()),
            shape: gradient.gradient_type,
            repeat: gradient.repeat_mode,
            focal_point: gradient.focal_point.to_f32().clamp(-0.98, 0.98),
            linear_rgb: gradient.interpolation == GradientInterpolation::LinearRgb,
        }
    }

    fn find_t(&self, u: f32, v: f32) -> f32 {
        match self.shape {
            GradientType::Linear => u,
            GradientType::Radial => {
                let x = u * 2.0 - 1.0;
                let y = v * 2.0 - 1.0;
                (x * x + y * y).sqrt()
            }
            GradientType::Focal => {
                let x = u * 2.0 - 1.0;
                let y = v * 2.0 - 1.0;
                let mut dx = self.focal_point - x;
                let mut dy = 0.0 - y;
                let l = (dx * dx + dy * dy).sqrt();
                dx /= l;
                dy /= l;
                l / ((1.0 - self.focal_point * self.focal_point * dy * dy).sqrt()
                    + self.focal_point * dx)
            }
        }
    }

    fn color(&self, u: f32, v: f32, mult: &[f32; 4], add: &[f32; 4]) -> [f32; 4] {
        let mut t = self.find_t(u, v);
        match self.repeat {
            GradientSpread::Pad => t = t.clamp(0.0, 1.0),
            GradientSpread::Reflect => {
                if t < 0.0 {
                    t = -t;
                }
                if (t as i32) & 1 == 0 {
                    t = fract(t);
                } else {
                    t = 1.0 - fract(t);
                }
            }
            GradientSpread::Repeat => t = fract(t),
        }

        let x = t * GRADIENT_LUT_SIZE as f32 - 0.5;
        let x_floor = x.floor();
        let weight = x - x_floor;
        let max_index = GRADIENT_LUT_SIZE as i32 - 1;
        let i0 = (x_floor as i32).clamp(0, max_index) as usize * 4;
        let i1 = (x_floor as i32 + 1).clamp(0, max_index) as usize * 4;
        let mut color = [0.0f32; 4];
        for (c, value) in color.iter_mut().enumerate() {
            let a = self.lut[i0 + c] as f32 / 255.0;
            let b = self.lut[i1 + c] as f32 / 255.0;
            *value = a + (b - a) * weight;
        }
        if self.linear_rgb {
            color = linear_to_srgb(color);
        }
        let mut out = [0.0f32; 4];
        for c in 0..4 {
            out[c] = (color[c] * mult[c] + add[c]).clamp(0.0, 1.0);
        }
        let alpha = out[3];
        [out[0] * alpha, out[1] * alpha, out[2] * alpha, alpha]
    }
}

fn fract(t: f32) -> f32 {
    t - t.floor()
}

fn linear_to_srgb(linear: [f32; 4]) -> [f32; 4] {
    let alpha = linear[3];
    let mut out = [0.0f32; 4];
    for c in 0..3 {
        let mut value = linear[c];
        if alpha > 0.0 {
            value /= alpha;
        }
        let converted = if value >= 0.0031308 {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        } else {
            12.92 * value
        };
        out[c] = converted * alpha;
    }
    out[3] = alpha;
    out
}

impl CpuMesh {
    pub fn from_mesh(mesh: &Mesh, max_vertices: usize) -> Option<Self> {
        let total: usize = mesh.draws.iter().map(|draw| draw.vertices.len()).sum();
        if total > max_vertices.min(u16::MAX as usize + 1) {
            return None;
        }
        let gradients: Vec<Arc<CpuGradient>> = mesh
            .gradients
            .iter()
            .map(|gradient| Arc::new(CpuGradient::new(gradient)))
            .collect();
        let mut draws = Vec::with_capacity(mesh.draws.len());
        for draw in &mesh.draws {
            let paint = match &draw.draw_type {
                DrawType::Color => CpuPaint::Color,
                DrawType::Gradient { matrix, gradient } => CpuPaint::Gradient {
                    matrix: *matrix,
                    gradient: gradients.get(*gradient)?.clone(),
                },
                DrawType::Bitmap(_) => return None,
            };
            if draw
                .indices
                .iter()
                .any(|&i| i as usize >= draw.vertices.len())
            {
                return None;
            }
            let mut colors: Vec<(u16, [u8; 4])> = Vec::new();
            if let CpuPaint::Color = paint {
                for (index, vertex) in draw.vertices.iter().enumerate() {
                    let color = [
                        vertex.color.r,
                        vertex.color.g,
                        vertex.color.b,
                        vertex.color.a,
                    ];
                    if colors.last().is_none_or(|&(_, last)| last != color) {
                        colors.push((index as u16, color));
                    }
                }
            }
            draws.push(CpuDraw {
                paint,
                positions: draw.vertices.iter().map(|v| [v.x, v.y]).collect(),
                colors: colors.into_boxed_slice(),
                indices: draw.indices.iter().map(|&index| index as u16).collect(),
            });
        }
        Some(Self { draws })
    }
}

struct PreparedDraw<'a> {
    draw: &'a CpuDraw,
    points: Vec<(i64, i64)>,
    mult: [f32; 4],
    add: [f32; 4],
    uv_map: Option<[f32; 6]>,
}

fn snap(value: f32) -> Option<i64> {
    let scaled = (value * SUBPIXEL).round();
    if scaled.is_finite() && scaled.abs() <= MAX_COORD {
        Some(scaled as i64)
    } else {
        None
    }
}

fn uv_map(transform: &Transform, matrix: &[[f32; 3]; 3]) -> Option<[f32; 6]> {
    let m = &transform.matrix;
    let (a, b, c, d) = (m.a as f64, m.b as f64, m.c as f64, m.d as f64);
    let tx = m.tx.to_pixels();
    let ty = m.ty.to_pixels();
    let det = a * d - b * c;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let ia = d / det;
    let ib = -b / det;
    let ic = -c / det;
    let id = a / det;
    let itx = -(ia * tx + ic * ty);
    let ity = -(ib * tx + id * ty);
    let g = matrix.map(|row| row.map(|value| value as f64));
    let u = [
        g[0][0] * ia + g[1][0] * ib,
        g[0][0] * ic + g[1][0] * id,
        g[0][0] * itx + g[1][0] * ity + g[2][0],
    ];
    let v = [
        g[0][1] * ia + g[1][1] * ib,
        g[0][1] * ic + g[1][1] * id,
        g[0][1] * itx + g[1][1] * ity + g[2][1],
    ];
    let out = [u[0], u[1], u[2], v[0], v[1], v[2]].map(|value| value as f32);
    out.iter().all(|value| value.is_finite()).then_some(out)
}

fn vertex_color(color: [u8; 4], mult: &[f32; 4], add: &[f32; 4]) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    for c in 0..4 {
        out[c] = (color[c] as f32 / 255.0 * mult[c] + add[c]).clamp(0.0, 1.0);
    }
    let alpha = out[3];
    [out[0] * alpha, out[1] * alpha, out[2] * alpha, alpha]
}

#[inline]
fn to_unorm(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

struct Source {
    scaled: [f32; 4],
    inverse: f32,
    opaque: Option<u32>,
    last: Option<(u32, u32)>,
}

impl Source {
    fn new(color: [f32; 4]) -> Self {
        Self {
            scaled: color.map(|c| c * 255.0 + 0.5),
            inverse: 1.0 - color[3],
            opaque: (color[3] >= 1.0).then(|| u32::from_le_bytes(color.map(to_unorm))),
            last: None,
        }
    }

    #[inline]
    fn over(&mut self, dst: u32) -> u32 {
        if let Some(opaque) = self.opaque {
            return opaque;
        }
        if let Some((from, to)) = self.last
            && from == dst
        {
            return to;
        }
        let d = dst.to_le_bytes();
        let mut out = [0u8; 4];
        for c in 0..4 {
            out[c] = (self.scaled[c] + d[c] as f32 * self.inverse).clamp(0.0, 255.0) as u8;
        }
        let out = u32::from_le_bytes(out);
        self.last = Some((dst, out));
        out
    }
}

#[inline]
fn ceil_div(n: i64, d: i64) -> i64 {
    n.div_euclid(d) + i64::from(n.rem_euclid(d) != 0)
}

#[inline]
fn limit_span(step: i64, value: i64, origin: i64, lo: &mut i64, hi: &mut i64) {
    if step > 0 {
        *lo = (*lo).max(origin + ceil_div(-value, step));
    } else if step < 0 {
        *hi = (*hi).min(origin + value.div_euclid(-step));
    } else if value < 0 {
        *lo = i64::MAX;
    }
}

pub fn rasterize(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    sample_count: u32,
    max_samples: u64,
    shapes: &[(&CpuMesh, &Transform)],
) -> Option<PixelRegion> {
    let samples = sample_positions(sample_count)?;
    if pixels.len() != width as usize * height as usize * 4 {
        return None;
    }

    let mut prepared = Vec::new();
    let mut min_x = i64::MAX;
    let mut min_y = i64::MAX;
    let mut max_x = i64::MIN;
    let mut max_y = i64::MIN;
    for (mesh, transform) in shapes {
        if transform.tz != 0.0 || transform.perspective_projection.is_some() {
            return None;
        }
        let m = &transform.matrix;
        let tx = m.tx.to_pixels() as f32;
        let ty = m.ty.to_pixels() as f32;
        let mult = transform.color_transform.mult_rgba_normalized();
        let add = transform.color_transform.add_rgba_normalized();
        for draw in &mesh.draws {
            let mut points = Vec::with_capacity(draw.positions.len());
            for &[x, y] in &draw.positions {
                let sx = snap(m.a * x + m.c * y + tx)?;
                let sy = snap(m.b * x + m.d * y + ty)?;
                points.push((sx, sy));
            }
            for &index in &draw.indices {
                let (x, y) = points[index as usize];
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
            let uv_map = match &draw.paint {
                CpuPaint::Color => None,
                CpuPaint::Gradient { matrix, .. } => match uv_map(transform, matrix) {
                    Some(map) => Some(map),
                    None => continue,
                },
            };
            prepared.push(PreparedDraw {
                draw,
                points,
                mult,
                add,
                uv_map,
            });
        }
    }

    if min_x > max_x {
        return Some(PixelRegion::for_region(0, 0, 0, 0));
    }
    let shift = SUBPIXEL_BITS as i64;
    let x0 = (min_x >> shift).clamp(0, width as i64);
    let y0 = (min_y >> shift).clamp(0, height as i64);
    let x1 = ((max_x >> shift) + 1).clamp(0, width as i64);
    let y1 = ((max_y >> shift) + 1).clamp(0, height as i64);
    if x1 <= x0 || y1 <= y0 {
        return Some(PixelRegion::for_region(0, 0, 0, 0));
    }
    let region_width = (x1 - x0) as usize;
    let region_height = (y1 - y0) as usize;
    if (region_width * region_height * samples.len()) as u64 > max_samples {
        return None;
    }

    let count = samples.len();
    let full_mask = (1u32 << count) - 1;
    let mut buffer = vec![0u32; region_width * region_height * count];
    for row in 0..region_height {
        let source_start = ((y0 as usize + row) * width as usize + x0 as usize) * 4;
        let source = &pixels[source_start..source_start + region_width * 4];
        let target = &mut buffer[row * region_width * count..(row + 1) * region_width * count];
        for (pixel, samples) in source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(target.chunks_exact_mut(count))
        {
            samples.fill(u32::from_le_bytes(*pixel));
        }
    }

    let one = 1i64 << shift;
    let mut sample_offsets = [[0i64; 3]; 16];
    for prepared in &prepared {
        let draw = prepared.draw;
        for triangle in draw.indices.as_chunks::<3>().0 {
            let mut i = triangle.map(|index| index as usize);
            let mut p = i.map(|index| prepared.points[index]);
            let area =
                (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
            if area == 0 {
                continue;
            }
            if area < 0 {
                p.swap(1, 2);
                i.swap(1, 2);
            }

            let tri_min_y = p[0].1.min(p[1].1).min(p[2].1);
            let tri_max_y = p[0].1.max(p[1].1).max(p[2].1);
            let tri_min_x = p[0].0.min(p[1].0).min(p[2].0);
            let tri_max_x = p[0].0.max(p[1].0).max(p[2].0);
            let px0 = (tri_min_x >> shift).max(x0);
            let px1 = ((tri_max_x >> shift) + 1).min(x1);
            let py0 = (tri_min_y >> shift).max(y0);
            let py1 = ((tri_max_y >> shift) + 1).min(y1);
            if px1 <= px0 || py1 <= py0 {
                continue;
            }

            let mut edges = [(0i64, 0i64, 0i64); 3];
            for (e, edge) in edges.iter_mut().enumerate() {
                let a = p[e];
                let b = p[(e + 1) % 3];
                let dx = b.0 - a.0;
                let dy = b.1 - a.1;
                let top_left = (dy == 0 && dx > 0) || dy < 0;
                let bias = if top_left { 0 } else { -1 };
                *edge = (-dy, dx, dy * a.0 - dx * a.1 + bias);
            }
            let mut max_offset = [i64::MIN; 3];
            let mut min_offset = [i64::MAX; 3];
            for (s, &(sx, sy)) in samples.iter().enumerate() {
                for e in 0..3 {
                    let offset = edges[e].0 * sx + edges[e].1 * sy;
                    sample_offsets[s][e] = offset;
                    max_offset[e] = max_offset[e].max(offset);
                    min_offset[e] = min_offset[e].min(offset);
                }
            }

            let mut flat = match &draw.paint {
                CpuPaint::Color => {
                    let c0 = draw.color(i[0]);
                    (c0 == draw.color(i[1]) && c0 == draw.color(i[2]))
                        .then(|| Source::new(vertex_color(c0, &prepared.mult, &prepared.add)))
                }
                CpuPaint::Gradient { .. } => None,
            };

            let fx = p.map(|v| v.0 as f32 / SUBPIXEL);
            let fy = p.map(|v| v.1 as f32 / SUBPIXEL);
            let det = (fx[1] - fx[0]) * (fy[2] - fy[0]) - (fy[1] - fy[0]) * (fx[2] - fx[0]);
            let corners = if flat.is_none() && matches!(draw.paint, CpuPaint::Color) {
                i.map(|index| vertex_color(draw.color(index), &prepared.mult, &prepared.add))
            } else {
                [[0.0; 4]; 3]
            };

            for py in py0..py1 {
                let mut row = [0i64; 3];
                let mut lo = px0;
                let mut hi = px1 - 1;
                let mut inner_lo = px0;
                let mut inner_hi = px1 - 1;
                for e in 0..3 {
                    let step = edges[e].0 * one;
                    row[e] = edges[e].0 * (px0 * one) + edges[e].1 * (py * one) + edges[e].2;
                    limit_span(step, row[e] + max_offset[e], px0, &mut lo, &mut hi);
                    limit_span(
                        step,
                        row[e] + min_offset[e],
                        px0,
                        &mut inner_lo,
                        &mut inner_hi,
                    );
                }
                if lo > hi {
                    continue;
                }
                let row_start = ((py - y0) as usize) * region_width;
                for px in lo..=hi {
                    let mask = if px >= inner_lo && px <= inner_hi {
                        full_mask
                    } else {
                        let step = (px - px0) * one;
                        let mut mask = 0u32;
                        for (s, offsets) in sample_offsets.iter().enumerate().take(count) {
                            if (0..3).all(|e| row[e] + edges[e].0 * step + offsets[e] >= 0) {
                                mask |= 1 << s;
                            }
                        }
                        mask
                    };
                    if mask == 0 {
                        continue;
                    }

                    let mut computed;
                    let source = match flat.as_mut() {
                        Some(source) => source,
                        None => {
                            let cx = px as f32 + 0.5;
                            let cy = py as f32 + 0.5;
                            let color = match &draw.paint {
                                CpuPaint::Color => {
                                    let w1 = ((cx - fx[0]) * (fy[2] - fy[0])
                                        - (cy - fy[0]) * (fx[2] - fx[0]))
                                        / det;
                                    let w2 = ((fx[1] - fx[0]) * (cy - fy[0])
                                        - (fy[1] - fy[0]) * (cx - fx[0]))
                                        / det;
                                    let w0 = 1.0 - w1 - w2;
                                    let mut out = [0.0f32; 4];
                                    for (c, value) in out.iter_mut().enumerate() {
                                        *value = corners[0][c] * w0
                                            + corners[1][c] * w1
                                            + corners[2][c] * w2;
                                    }
                                    out
                                }
                                CpuPaint::Gradient { gradient, .. } => {
                                    let map = prepared.uv_map.unwrap_or_default();
                                    let u = map[0] * cx + map[1] * cy + map[2];
                                    let v = map[3] * cx + map[4] * cy + map[5];
                                    gradient.color(u, v, &prepared.mult, &prepared.add)
                                }
                            };
                            computed = Source::new(color);
                            &mut computed
                        }
                    };

                    let base = (row_start + (px - x0) as usize) * count;
                    let pixel = &mut buffer[base..base + count];
                    if mask == full_mask {
                        let first = pixel[0];
                        if pixel.iter().all(|&sample| sample == first) {
                            pixel.fill(source.over(first));
                            continue;
                        }
                    }
                    let mut bits = mask;
                    while bits != 0 {
                        let s = bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        pixel[s] = source.over(pixel[s]);
                    }
                }
            }
        }
    }

    let half = (count / 2) as u32;
    for row in 0..region_height {
        let target_start = ((y0 as usize + row) * width as usize + x0 as usize) * 4;
        let target = &mut pixels[target_start..target_start + region_width * 4];
        let source = &buffer[row * region_width * count..(row + 1) * region_width * count];
        for (pixel, samples) in target
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(source.chunks_exact(count))
        {
            let first = samples[0];
            if samples.iter().all(|&sample| sample == first) {
                *pixel = first.to_le_bytes();
                continue;
            }
            let mut sum = [0u32; 4];
            for sample in samples {
                for (c, value) in sample.to_le_bytes().iter().enumerate() {
                    sum[c] += *value as u32;
                }
            }
            *pixel = sum.map(|value| ((value + half) / count as u32) as u8);
        }
    }

    Some(PixelRegion::for_region(
        x0 as u32,
        y0 as u32,
        region_width as u32,
        region_height as u32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::Matrix;
    use crate::tessellator::{Draw, Vertex};
    use swf::{Color, Twips};

    fn quad_mesh(x0: f32, y0: f32, x1: f32, y1: f32, color: Color) -> CpuMesh {
        let vertex = |x, y| Vertex { x, y, color };
        let mesh = Mesh {
            draws: vec![Draw {
                draw_type: DrawType::Color,
                vertices: vec![
                    vertex(x0, y0),
                    vertex(x1, y0),
                    vertex(x1, y1),
                    vertex(x0, y1),
                ],
                indices: vec![0, 1, 2, 0, 2, 3],
                mask_index_count: 6,
            }],
            gradients: vec![],
        };
        CpuMesh::from_mesh(&mesh, MAX_CPU_MESH_VERTICES).expect("small mesh")
    }

    fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    #[test]
    fn pixel_aligned_quad_covers_exact_pixels() {
        let mesh = quad_mesh(2.0, 3.0, 6.0, 5.0, Color::from_rgba(0xFF10_2030));
        let mut pixels = vec![0u8; 8 * 8 * 4];
        for samples in [1, 2, 4, 8, 16] {
            pixels.fill(0);
            let region = rasterize(
                &mut pixels,
                8,
                8,
                samples,
                LARGE_CPU_RASTER_SAMPLES,
                &[(&mesh, &Transform::default())],
            )
            .expect("supported");
            assert!(region.x_min <= 2 && region.x_max >= 6);
            for y in 0..8 {
                for x in 0..8 {
                    let inside = (2..6).contains(&x) && (3..5).contains(&y);
                    let expected = if inside {
                        [0x10, 0x20, 0x30, 0xFF]
                    } else {
                        [0; 4]
                    };
                    assert_eq!(
                        pixel(&pixels, 8, x, y),
                        expected,
                        "{samples} samples at {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn shared_diagonal_is_blended_once() {
        let mesh = quad_mesh(0.0, 0.0, 7.0, 7.0, Color::from_rgba(0x80FF_FFFF));
        let mut pixels = vec![0u8; 8 * 8 * 4];
        rasterize(
            &mut pixels,
            8,
            8,
            4,
            LARGE_CPU_RASTER_SAMPLES,
            &[(&mesh, &Transform::default())],
        )
        .expect("supported");
        let reference = pixel(&pixels, 8, 1, 1);
        assert_eq!(reference[3], 0x80);
        for y in 0..7 {
            for x in 0..7 {
                assert_eq!(pixel(&pixels, 8, x, y), reference, "{x},{y}");
            }
        }
    }

    #[test]
    fn adjacent_quads_leave_no_seam() {
        let left = quad_mesh(0.0, 0.0, 3.3, 4.0, Color::from_rgba(0xFF00_00FF));
        let right = quad_mesh(3.3, 0.0, 6.0, 4.0, Color::from_rgba(0xFF00_00FF));
        let mut pixels = vec![0u8; 8 * 8 * 4];
        let identity = Transform::default();
        rasterize(
            &mut pixels,
            8,
            8,
            4,
            LARGE_CPU_RASTER_SAMPLES,
            &[(&left, &identity), (&right, &identity)],
        )
        .expect("supported");
        for x in 0..6 {
            assert_eq!(pixel(&pixels, 8, x, 1), [0, 0, 0xFF, 0xFF], "{x}");
        }
    }

    #[test]
    fn partial_coverage_resolves_to_sample_average() {
        let mesh = quad_mesh(0.0, 0.0, 1.5, 1.0, Color::from_rgba(0xFFFF_FFFF));
        let mut pixels = vec![0u8; 4 * 4 * 4];
        rasterize(
            &mut pixels,
            4,
            4,
            4,
            LARGE_CPU_RASTER_SAMPLES,
            &[(&mesh, &Transform::default())],
        )
        .expect("supported");
        assert_eq!(pixel(&pixels, 4, 0, 0), [255; 4]);
        assert_eq!(pixel(&pixels, 4, 1, 0), [128; 4]);
        assert_eq!(pixel(&pixels, 4, 2, 0), [0; 4]);
    }

    #[test]
    fn transform_and_color_transform_are_applied() {
        let mesh = quad_mesh(0.0, 0.0, 1.0, 1.0, Color::from_rgba(0xFFFF_8000));
        let transform = Transform {
            matrix: Matrix::create_box(2.0, 3.0, Twips::from_pixels(1.0), Twips::from_pixels(2.0)),
            color_transform: swf::ColorTransform {
                a_multiply: swf::Fixed8::from_f32(0.5),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; 6 * 6 * 4];
        let region = rasterize(
            &mut pixels,
            6,
            6,
            4,
            LARGE_CPU_RASTER_SAMPLES,
            &[(&mesh, &transform)],
        )
        .expect("supported");
        assert_eq!((region.x_min, region.y_min), (1, 2));
        assert_eq!(pixel(&pixels, 6, 1, 2), [128, 64, 0, 128]);
        assert_eq!(pixel(&pixels, 6, 2, 4), [128, 64, 0, 128]);
        assert_eq!(pixel(&pixels, 6, 3, 2), [0; 4]);
        assert_eq!(pixel(&pixels, 6, 1, 5), [0; 4]);
    }

    #[test]
    fn unsupported_inputs_leave_pixels_untouched() {
        let mesh = quad_mesh(0.0, 0.0, 2.0, 2.0, Color::from_rgba(0xFFFF_FFFF));
        let mut pixels = vec![7u8; 4 * 4 * 4];
        assert!(
            rasterize(
                &mut pixels,
                4,
                4,
                3,
                LARGE_CPU_RASTER_SAMPLES,
                &[(&mesh, &Transform::default())]
            )
            .is_none()
        );
        let deep = Transform {
            tz: 2.0,
            ..Default::default()
        };
        assert!(
            rasterize(
                &mut pixels,
                4,
                4,
                4,
                LARGE_CPU_RASTER_SAMPLES,
                &[(&mesh, &deep)]
            )
            .is_none()
        );
        assert!(pixels.iter().all(|&value| value == 7));
    }
}
