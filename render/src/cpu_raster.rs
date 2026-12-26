use crate::bitmap::{PixelRegion, PixelSnapping};
use crate::matrix::Matrix;
use crate::shape_utils::GradientType;
use crate::tessellator::{DrawType, GRADIENT_LUT_SIZE, Gradient, Mesh};
use crate::transform::Transform;
use std::sync::Arc;
use swf::{Color, ColorTransform, GradientInterpolation, GradientSpread};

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
    mask_index_count: usize,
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
                mask_index_count: (draw.mask_index_count as usize).min(draw.indices.len()),
            });
        }
        Some(Self { draws })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CpuBitmap<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
}

#[inline(always)]
fn unpack(texel: u32) -> [f32; 4] {
    texel.to_le_bytes().map(|value| value as f32 / 255.0)
}

impl CpuBitmap<'_> {
    #[inline(always)]
    fn sample(&self, u: f32, v: f32, smoothing: bool) -> Option<[f32; 4]> {
        let texels = self.rgba.as_chunks::<4>().0;
        let right = self.width as i32 - 1;
        let bottom = self.height as i32 - 1;
        let texel = |x: i32, y: i32| {
            let x = x.max(0).min(right) as usize;
            let y = y.max(0).min(bottom) as usize;
            u32::from_le_bytes(texels[y * self.width as usize + x])
        };
        if !smoothing {
            let texel = texel(u.floor() as i32, v.floor() as i32);
            return (texel != 0).then(|| unpack(texel));
        }
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (u.floor(), v.floor());
        let (wx, wy) = (u - x, v - y);
        let (x, y) = (x as i32, y as i32);
        let corners = [
            texel(x, y),
            texel(x.saturating_add(1), y),
            texel(x, y.saturating_add(1)),
            texel(x.saturating_add(1), y.saturating_add(1)),
        ];
        if corners == [corners[0]; 4] {
            return (corners[0] != 0).then(|| unpack(corners[0]));
        }
        let corners = corners.map(unpack);
        let mut out = [0.0f32; 4];
        for (c, value) in out.iter_mut().enumerate() {
            let top = corners[0][c] + (corners[1][c] - corners[0][c]) * wx;
            let bottom = corners[2][c] + (corners[3][c] - corners[2][c]) * wx;
            *value = top + (bottom - top) * wy;
        }
        Some(out)
    }
}

#[derive(Debug)]
pub enum CpuCommand<'a> {
    Mesh {
        mesh: &'a CpuMesh,
        transform: &'a Transform,
    },
    Rect {
        color: Color,
        matrix: Matrix,
    },
    Bitmap {
        bitmap: CpuBitmap<'a>,
        transform: &'a Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
    },
    PushMask,
    ActivateMask,
    DeactivateMask,
    PopMask,
}

const QUAD_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

#[derive(Clone, Copy)]
enum PreparedPaint<'a> {
    Vertex(&'a CpuDraw),
    Solid([f32; 4]),
    Gradient(&'a CpuGradient, [f32; 6]),
    Bitmap {
        bitmap: CpuBitmap<'a>,
        map: [f32; 6],
        smoothing: bool,
        tinted: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stencil {
    Ignore,
    Draw(u8),
    Test(u8),
    Clear(u8),
}

impl Stencil {
    fn writes_color(self) -> bool {
        matches!(self, Stencil::Ignore | Stencil::Test(_))
    }
}

struct PreparedDraw<'a> {
    paint: PreparedPaint<'a>,
    indices: &'a [u16],
    points: Vec<(i64, i64)>,
    mult: [f32; 4],
    add: [f32; 4],
    stencil: Stencil,
}

#[derive(Clone, Copy)]
struct Bounds {
    min_x: i64,
    min_y: i64,
    max_x: i64,
    max_y: i64,
}

impl Bounds {
    const EMPTY: Self = Self {
        min_x: i64::MAX,
        min_y: i64::MAX,
        max_x: i64::MIN,
        max_y: i64::MIN,
    };

    fn is_empty(&self) -> bool {
        self.min_x > self.max_x || self.min_y > self.max_y
    }

    fn include(&mut self, (x, y): (i64, i64)) {
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
    }

    fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    fn intersection(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.max(other.min_x),
            min_y: self.min_y.max(other.min_y),
            max_x: self.max_x.min(other.max_x),
            max_y: self.max_y.min(other.max_y),
        }
    }
}

struct Preparation<'a> {
    draws: Vec<PreparedDraw<'a>>,
    stencil: Stencil,
    masks: Vec<Bounds>,
    content: Bounds,
}

impl<'a> Preparation<'a> {
    fn add(
        &mut self,
        paint: PreparedPaint<'a>,
        positions: &[[f32; 2]],
        indices: &'a [u16],
        matrix: &Matrix,
        color_transform: &ColorTransform,
    ) -> Option<()> {
        let tx = matrix.tx.to_pixels() as f32;
        let ty = matrix.ty.to_pixels() as f32;
        let mut points = Vec::with_capacity(positions.len());
        for &[x, y] in positions {
            let sx = snap(matrix.a * x + matrix.c * y + tx)?;
            let sy = snap(matrix.b * x + matrix.d * y + ty)?;
            points.push((sx, sy));
        }
        let mut bounds = Bounds::EMPTY;
        for &index in indices {
            bounds.include(points[index as usize]);
        }
        match self.stencil {
            Stencil::Draw(_) => {
                if let Some(mask) = self.masks.last_mut() {
                    *mask = mask.union(bounds);
                }
            }
            Stencil::Clear(_) => {}
            Stencil::Ignore | Stencil::Test(_) => {
                for mask in &self.masks {
                    bounds = bounds.intersection(*mask);
                }
                if bounds.is_empty() {
                    return Some(());
                }
                self.content = self.content.union(bounds);
            }
        }
        self.draws.push(PreparedDraw {
            paint,
            indices,
            points,
            mult: color_transform.mult_rgba_normalized(),
            add: color_transform.add_rgba_normalized(),
            stencil: self.stencil,
        });
        Some(())
    }

    fn command(&mut self, command: &CpuCommand<'a>) -> Option<()> {
        match command {
            CpuCommand::Mesh { mesh, transform } => {
                check_flat(transform)?;
                for draw in &mesh.draws {
                    let paint = match &draw.paint {
                        CpuPaint::Color => PreparedPaint::Vertex(draw),
                        CpuPaint::Gradient { matrix, gradient } => {
                            match uv_map(&transform.matrix, matrix) {
                                Some(map) => PreparedPaint::Gradient(gradient, map),
                                None => continue,
                            }
                        }
                    };
                    let indices = if self.stencil.writes_color() {
                        &draw.indices[..]
                    } else {
                        &draw.indices[..draw.mask_index_count]
                    };
                    self.add(
                        paint,
                        &draw.positions,
                        indices,
                        &transform.matrix,
                        &transform.color_transform,
                    )?;
                }
            }
            CpuCommand::Rect { color, matrix } => {
                let color_transform = ColorTransform::multiply_from(*color);
                let paint = PreparedPaint::Solid(vertex_color(
                    [255; 4],
                    &color_transform.mult_rgba_normalized(),
                    &color_transform.add_rgba_normalized(),
                ));
                self.add(
                    paint,
                    &quad(1.0, 1.0),
                    &QUAD_INDICES,
                    matrix,
                    &color_transform,
                )?;
            }
            CpuCommand::Bitmap {
                bitmap,
                transform,
                smoothing,
                pixel_snapping,
            } => {
                check_flat(transform)?;
                let expected = bitmap.width as usize * bitmap.height as usize * 4;
                if expected == 0 || bitmap.rgba.len() != expected {
                    return None;
                }
                let mut matrix = transform.matrix;
                pixel_snapping.apply(&mut matrix);
                let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                let Some(map) = uv_map(&matrix, &identity) else {
                    return Some(());
                };
                let paint = PreparedPaint::Bitmap {
                    bitmap: *bitmap,
                    map,
                    smoothing: *smoothing,
                    tinted: transform.color_transform != ColorTransform::default(),
                };
                self.add(
                    paint,
                    &quad(bitmap.width as f32, bitmap.height as f32),
                    &QUAD_INDICES,
                    &matrix,
                    &transform.color_transform,
                )?;
            }
            CpuCommand::PushMask => {
                if !self.stencil.writes_color() {
                    return None;
                }
                self.stencil = Stencil::Draw(u8::try_from(self.masks.len()).ok()?);
                self.masks.push(Bounds::EMPTY);
            }
            CpuCommand::ActivateMask => {
                self.stencil = Stencil::Test(u8::try_from(self.masks.len()).ok()?);
            }
            CpuCommand::DeactivateMask => {
                self.stencil = Stencil::Clear(u8::try_from(self.masks.len()).ok()?);
            }
            CpuCommand::PopMask => {
                self.masks.pop()?;
                self.stencil = match self.masks.len() {
                    0 => Stencil::Ignore,
                    count => Stencil::Test(count as u8),
                };
            }
        }
        Some(())
    }
}

fn check_flat(transform: &Transform) -> Option<()> {
    (transform.tz == 0.0 && transform.perspective_projection.is_none()).then_some(())
}

fn quad(width: f32, height: f32) -> [[f32; 2]; 4] {
    [[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]]
}

#[inline(always)]
fn transform_color(color: [f32; 4], mult: &[f32; 4], add: &[f32; 4]) -> [f32; 4] {
    let alpha = color[3];
    if alpha <= 0.0 {
        return color;
    }
    let mut out = [color[0] / alpha, color[1] / alpha, color[2] / alpha, alpha];
    for c in 0..4 {
        out[c] = (out[c] * mult[c] + add[c]).clamp(0.0, 1.0);
    }
    let alpha = out[3];
    [out[0] * alpha, out[1] * alpha, out[2] * alpha, alpha]
}

fn snap(value: f32) -> Option<i64> {
    let scaled = (value * SUBPIXEL).round();
    if scaled.is_finite() && scaled.abs() <= MAX_COORD {
        Some(scaled as i64)
    } else {
        None
    }
}

fn uv_map(m: &Matrix, matrix: &[[f32; 3]; 3]) -> Option<[f32; 6]> {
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

#[inline(always)]
fn blend(color: [f32; 4], dst: u32) -> u32 {
    if color[3] >= 1.0 {
        return u32::from_le_bytes(color.map(to_unorm));
    }
    let inverse = 1.0 - color[3];
    let d = dst.to_le_bytes();
    let mut out = [0u8; 4];
    for c in 0..4 {
        out[c] = (color[c] * 255.0 + 0.5 + d[c] as f32 * inverse).clamp(0.0, 255.0) as u8;
    }
    u32::from_le_bytes(out)
}

struct Canvas<'a> {
    pixels: &'a mut [[u8; 4]],
    width: usize,
    origin: (i64, i64),
    region_width: usize,
    count: usize,
    split: Vec<u32>,
    samples: Vec<u32>,
    owners: Vec<usize>,
}

impl Canvas<'_> {
    fn split_row(&self, py: i64) -> usize {
        (py - self.origin.1) as usize * self.region_width
    }

    fn cover(&mut self, px: i64, py: i64, mask: u32, full: bool, source: &mut Source) {
        let index = py as usize * self.width + px as usize;
        let slot = self.split_row(py) + (px - self.origin.0) as usize;
        if self.split[slot] == 0 {
            let pixel = &mut self.pixels[index];
            let before = u32::from_le_bytes(*pixel);
            let after = source.over(before);
            if full || before == after {
                *pixel = after.to_le_bytes();
                return;
            }
            self.owners.push(index);
            self.split[slot] = self.owners.len() as u32;
            self.samples
                .extend((0..self.count).map(|s| if mask & (1 << s) != 0 { after } else { before }));
            return;
        }
        let start = (self.split[slot] as usize - 1) * self.count;
        for (s, sample) in self.samples[start..start + self.count]
            .iter_mut()
            .enumerate()
        {
            if mask & (1 << s) != 0 {
                *sample = source.over(*sample);
            }
        }
    }

    fn resolve(&mut self) {
        let half = (self.count / 2) as u32;
        for (&index, samples) in self
            .owners
            .iter()
            .zip(self.samples.chunks_exact(self.count))
        {
            let mut sum = [0u32; 4];
            for sample in samples {
                for (c, value) in sample.to_le_bytes().iter().enumerate() {
                    sum[c] += *value as u32;
                }
            }
            self.pixels[index] = sum.map(|value| ((value + half) / self.count as u32) as u8);
        }
    }
}

struct BitmapSpan<'a> {
    bitmap: CpuBitmap<'a>,
    map: [f32; 6],
    tint: Option<([f32; 4], [f32; 4])>,
}

impl BitmapSpan<'_> {
    #[inline(always)]
    fn color<const SMOOTHING: bool>(&self, px: i64, cy: f32) -> Option<[f32; 4]> {
        let cx = px as f32 + 0.5;
        let map = &self.map;
        let u = map[0] * cx + map[1] * cy + map[2];
        let v = map[3] * cx + map[4] * cy + map[5];
        let color = self.bitmap.sample(u, v, SMOOTHING)?;
        Some(match &self.tint {
            Some((mult, add)) => transform_color(color, mult, add),
            None => color,
        })
    }

    fn fill<const SMOOTHING: bool>(
        &self,
        canvas: &mut Canvas<'_>,
        py: i64,
        lo: i64,
        hi: i64,
        full_mask: u32,
    ) {
        let cy = py as f32 + 0.5;
        let row = py as usize * canvas.width;
        let split_row = canvas.split_row(py);
        let columns = (lo - canvas.origin.0) as usize..(hi + 1 - canvas.origin.0) as usize;
        for (offset, px) in columns.zip(lo..) {
            let Some(color) = self.color::<SMOOTHING>(px, cy) else {
                continue;
            };
            if canvas.split[split_row + offset] == 0 {
                let pixel = &mut canvas.pixels[row + px as usize];
                *pixel = blend(color, u32::from_le_bytes(*pixel)).to_le_bytes();
            } else {
                canvas.cover(px, py, full_mask, true, &mut Source::new(color));
            }
        }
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
    commands: &[CpuCommand<'_>],
) -> Option<PixelRegion> {
    let samples = sample_positions(sample_count)?;
    if pixels.len() != width as usize * height as usize * 4 {
        return None;
    }

    let mut preparation = Preparation {
        draws: Vec::with_capacity(commands.len()),
        stencil: Stencil::Ignore,
        masks: Vec::new(),
        content: Bounds::EMPTY,
    };
    for command in commands {
        preparation.command(command)?;
    }
    let Preparation {
        draws: mut prepared,
        content,
        ..
    } = preparation;
    while prepared
        .last()
        .is_some_and(|draw| !draw.stencil.writes_color())
    {
        prepared.pop();
    }

    if content.is_empty() {
        return Some(PixelRegion::for_region(0, 0, 0, 0));
    }
    let shift = SUBPIXEL_BITS as i64;
    let x0 = (content.min_x >> shift).clamp(0, width as i64);
    let y0 = (content.min_y >> shift).clamp(0, height as i64);
    let x1 = ((content.max_x >> shift) + 1).clamp(0, width as i64);
    let y1 = ((content.max_y >> shift) + 1).clamp(0, height as i64);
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
    let mut canvas = Canvas {
        pixels: pixels.as_chunks_mut::<4>().0,
        width: width as usize,
        origin: (x0, y0),
        region_width,
        count,
        split: vec![0; region_width * region_height],
        samples: Vec::new(),
        owners: Vec::new(),
    };

    let mut stencil_buffer = if prepared.iter().all(|draw| draw.stencil == Stencil::Ignore) {
        Vec::new()
    } else {
        vec![0u8; region_width * region_height * count]
    };

    let one = 1i64 << shift;
    let mut sample_offsets = [[0i64; 3]; 16];
    for prepared in &prepared {
        let span = match &prepared.paint {
            PreparedPaint::Bitmap {
                bitmap,
                map,
                smoothing,
                tinted,
            } => Some((
                BitmapSpan {
                    bitmap: *bitmap,
                    map: *map,
                    tint: tinted.then_some((prepared.mult, prepared.add)),
                },
                *smoothing,
            )),
            _ => None,
        };
        for triangle in prepared.indices.as_chunks::<3>().0 {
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

            let mut corners = [[0.0; 4]; 3];
            let mut flat = match &prepared.paint {
                PreparedPaint::Vertex(draw) => {
                    let colors = i.map(|index| draw.color(index));
                    if colors[0] == colors[1] && colors[0] == colors[2] {
                        Some(Source::new(vertex_color(
                            colors[0],
                            &prepared.mult,
                            &prepared.add,
                        )))
                    } else {
                        corners =
                            colors.map(|color| vertex_color(color, &prepared.mult, &prepared.add));
                        None
                    }
                }
                PreparedPaint::Solid(color) => Some(Source::new(*color)),
                PreparedPaint::Gradient(..) | PreparedPaint::Bitmap { .. } => None,
            };

            let fx = p.map(|v| v.0 as f32 / SUBPIXEL);
            let fy = p.map(|v| v.1 as f32 / SUBPIXEL);
            let det = (fx[1] - fx[0]) * (fy[2] - fy[0]) - (fy[1] - fy[0]) * (fx[2] - fx[0]);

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
                let mut next = lo;
                while next <= hi {
                    let px = next;
                    if px == inner_lo
                        && px <= inner_hi
                        && prepared.stencil == Stencil::Ignore
                        && let Some((span, smoothing)) = &span
                    {
                        if *smoothing {
                            span.fill::<true>(&mut canvas, py, px, inner_hi, full_mask);
                        } else {
                            span.fill::<false>(&mut canvas, py, px, inner_hi, full_mask);
                        }
                        next = inner_hi + 1;
                        continue;
                    }
                    next += 1;
                    let mut mask = if px >= inner_lo && px <= inner_hi {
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
                    let base = (row_start + (px - x0) as usize) * count;
                    if prepared.stencil != Stencil::Ignore {
                        let stencil = &mut stencil_buffer[base..base + count];
                        let reference = match prepared.stencil {
                            Stencil::Ignore => 0,
                            Stencil::Draw(value) | Stencil::Test(value) | Stencil::Clear(value) => {
                                value
                            }
                        };
                        for (s, value) in stencil.iter_mut().enumerate() {
                            if mask & (1 << s) == 0 {
                                continue;
                            }
                            if *value != reference {
                                mask &= !(1 << s);
                                continue;
                            }
                            match prepared.stencil {
                                Stencil::Draw(_) => *value += 1,
                                Stencil::Clear(_) => *value -= 1,
                                Stencil::Test(_) | Stencil::Ignore => {}
                            }
                        }
                        if mask == 0 || !prepared.stencil.writes_color() {
                            continue;
                        }
                    }

                    let mut computed;
                    let source = match flat.as_mut() {
                        Some(source) => source,
                        None => {
                            let cx = px as f32 + 0.5;
                            let cy = py as f32 + 0.5;
                            let color = match &prepared.paint {
                                PreparedPaint::Solid(color) => *color,
                                PreparedPaint::Vertex(_) => {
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
                                PreparedPaint::Gradient(gradient, map) => {
                                    let u = map[0] * cx + map[1] * cy + map[2];
                                    let v = map[3] * cx + map[4] * cy + map[5];
                                    gradient.color(u, v, &prepared.mult, &prepared.add)
                                }
                                PreparedPaint::Bitmap { .. } => {
                                    let color = match &span {
                                        Some((span, true)) => span.color::<true>(px, cy),
                                        Some((span, false)) => span.color::<false>(px, cy),
                                        None => None,
                                    };
                                    match color {
                                        Some(color) => color,
                                        None => continue,
                                    }
                                }
                            };
                            computed = Source::new(color);
                            &mut computed
                        }
                    };

                    canvas.cover(px, py, mask, mask == full_mask, source);
                }
            }
        }
    }
    canvas.resolve();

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
    use crate::tessellator::{Draw, Vertex};
    use swf::Twips;

    fn mesh_command<'a>(mesh: &'a CpuMesh, transform: &'a Transform) -> CpuCommand<'a> {
        CpuCommand::Mesh { mesh, transform }
    }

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
                &[mesh_command(&mesh, &Transform::default())],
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
            &[mesh_command(&mesh, &Transform::default())],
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
            &[
                mesh_command(&left, &identity),
                mesh_command(&right, &identity),
            ],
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
            &[mesh_command(&mesh, &Transform::default())],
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
            &[mesh_command(&mesh, &transform)],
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
                &[mesh_command(&mesh, &Transform::default())]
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
                &[mesh_command(&mesh, &deep)]
            )
            .is_none()
        );
        assert!(pixels.iter().all(|&value| value == 7));
    }

    struct Random(u32);

    impl Random {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (self.next() % 4096) as f32 / 4096.0 * (high - low)
        }

        fn image(&mut self, width: u32, height: u32) -> Vec<u8> {
            let mut rgba = Vec::new();
            for _ in 0..width * height {
                let kind = self.next() % 4;
                let value = self.next();
                let alpha = match kind {
                    0 => 0,
                    1 => (value >> 24) as u8,
                    _ => 255,
                };
                for shift in [0, 8, 16] {
                    let channel = (value >> shift) as u8;
                    rgba.push((channel as u32 * alpha as u32 / 255) as u8);
                }
                rgba.push(alpha);
            }
            rgba
        }

        fn transform(&mut self) -> Transform {
            let color_transform = match self.next() % 3 {
                0 => swf::ColorTransform::default(),
                1 => swf::ColorTransform {
                    a_multiply: swf::Fixed8::from_f32(self.range(0.0, 1.0)),
                    ..Default::default()
                },
                _ => swf::ColorTransform {
                    r_multiply: swf::Fixed8::from_f32(self.range(0.0, 2.0)),
                    g_add: (self.next() % 200) as i16 - 100,
                    a_add: (self.next() % 100) as i16 - 50,
                    ..Default::default()
                },
            };
            Transform {
                matrix: Matrix {
                    a: self.range(-2.0, 2.0),
                    b: self.range(-1.0, 1.0),
                    c: self.range(-1.0, 1.0),
                    d: self.range(-2.0, 2.0),
                    tx: Twips::from_pixels(self.range(0.0, 40.0) as f64),
                    ty: Twips::from_pixels(self.range(0.0, 40.0) as f64),
                },
                color_transform,
                ..Default::default()
            }
        }
    }

    #[test]
    fn random_scenes_keep_their_exact_pixels() {
        let mut random = Random(0x1234_5678);
        let mut hashes = Vec::new();
        for sample_count in [1, 2, 4, 8, 16] {
            let mut hash = 0xCBF2_9CE4_8422_2325u64;
            for scene in 0..60 {
                let image = random.image(17, 13);
                let transforms: Vec<_> = (0..5).map(|_| random.transform()).collect();
                let mesh = quad_mesh(
                    random.range(-9.0, 0.0),
                    random.range(-9.0, 0.0),
                    random.range(1.0, 20.0),
                    random.range(1.0, 20.0),
                    Color::from_rgba(random.next()),
                );
                let bitmap = |transform, smoothing| CpuCommand::Bitmap {
                    bitmap: CpuBitmap {
                        width: 17,
                        height: 13,
                        rgba: &image,
                    },
                    transform,
                    smoothing,
                    pixel_snapping: PixelSnapping::Never,
                };
                let mut commands = vec![
                    bitmap(&transforms[0], true),
                    mesh_command(&mesh, &transforms[1]),
                    bitmap(&transforms[2], false),
                ];
                if scene % 2 == 1 {
                    commands.extend([
                        CpuCommand::PushMask,
                        mesh_command(&mesh, &transforms[3]),
                        CpuCommand::ActivateMask,
                        bitmap(&transforms[4], true),
                        CpuCommand::DeactivateMask,
                        mesh_command(&mesh, &transforms[3]),
                        CpuCommand::PopMask,
                    ]);
                }
                commands.push(bitmap(&transforms[1], true));
                let mut pixels = random.image(48, 40);
                rasterize(
                    &mut pixels,
                    48,
                    40,
                    sample_count,
                    LARGE_CPU_RASTER_SAMPLES,
                    &commands,
                )
                .expect("supported");
                for byte in pixels {
                    hash = (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01B3);
                }
            }
            hashes.push(hash);
        }
        assert_eq!(
            hashes,
            [
                0xAE2F_8832_361B_1371,
                0x7F56_953B_7543_6F9B,
                0xAD5C_ACDE_62E2_8BAF,
                0xA56E_E379_F19C_53C6,
                0x7994_2536_1DBB_CE12,
            ]
        );
    }
}
