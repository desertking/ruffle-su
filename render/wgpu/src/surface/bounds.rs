use crate::as_texture;
use crate::mesh::as_mesh;
use ruffle_render::bitmap::PixelRegion;
use ruffle_render::commands::{Command, CommandList, RenderBlendMode};
use ruffle_render::matrix::Matrix;
use ruffle_render::transform::Transform;
use swf::{BlendMode, ColorTransform, Fixed8, Twips};

const PADDING: f32 = 2.0;
const EDGE_TOLERANCE: f32 = 1.0 / 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    x_min: f32,
    y_min: f32,
    x_max: f32,
    y_max: f32,
}

impl Bounds {
    pub const EMPTY: Self = Self {
        x_min: f32::INFINITY,
        y_min: f32::INFINITY,
        x_max: f32::NEG_INFINITY,
        y_max: f32::NEG_INFINITY,
    };

    pub const EVERYTHING: Self = Self {
        x_min: f32::NEG_INFINITY,
        y_min: f32::NEG_INFINITY,
        x_max: f32::INFINITY,
        y_max: f32::INFINITY,
    };

    pub fn from_size(width: f32, height: f32) -> Self {
        Self {
            x_min: 0.0,
            y_min: 0.0,
            x_max: width,
            y_max: height,
        }
    }

    pub fn add_point(&mut self, x: f32, y: f32) {
        if x.is_nan() || y.is_nan() {
            *self = Self::EVERYTHING;
            return;
        }
        self.x_min = self.x_min.min(x);
        self.y_min = self.y_min.min(y);
        self.x_max = self.x_max.max(x);
        self.y_max = self.y_max.max(y);
    }

    pub fn touches(self, other: Self) -> bool {
        let shared = self.touched_pixels().intersection(other.touched_pixels());
        shared.x_min < shared.x_max && shared.y_min < shared.y_max
    }

    fn touched_pixels(self) -> Self {
        let inset = PADDING + EDGE_TOLERANCE;
        Self {
            x_min: (self.x_min + inset).floor(),
            y_min: (self.y_min + inset).floor(),
            x_max: (self.x_max - inset).ceil(),
            y_max: (self.y_max - inset).ceil(),
        }
    }

    fn is_empty(&self) -> bool {
        self.x_min > self.x_max || self.y_min > self.y_max
    }

    fn union(&mut self, other: Self) {
        self.x_min = self.x_min.min(other.x_min);
        self.y_min = self.y_min.min(other.y_min);
        self.x_max = self.x_max.max(other.x_max);
        self.y_max = self.y_max.max(other.y_max);
    }

    fn intersection(self, other: Self) -> Self {
        Self {
            x_min: self.x_min.max(other.x_min),
            y_min: self.y_min.max(other.y_min),
            x_max: self.x_max.min(other.x_max),
            y_max: self.y_max.min(other.y_max),
        }
    }

    fn padded(self) -> Self {
        Self {
            x_min: self.x_min - PADDING,
            y_min: self.y_min - PADDING,
            x_max: self.x_max + PADDING,
            y_max: self.y_max + PADDING,
        }
    }

    pub fn transformed(self, matrix: &Matrix) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        let tx = matrix.tx.to_pixels() as f32;
        let ty = matrix.ty.to_pixels() as f32;
        let mut result = Self::EMPTY;
        for (x, y) in [
            (self.x_min, self.y_min),
            (self.x_max, self.y_min),
            (self.x_max, self.y_max),
            (self.x_min, self.y_max),
        ] {
            result.add_point(
                matrix.a * x + matrix.c * y + tx,
                matrix.b * x + matrix.d * y + ty,
            );
        }
        result.padded()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayerArea {
    Empty,
    Full,
    Part(PixelRegion),
}

impl LayerArea {
    pub fn for_blend(commands: &CommandList, width: u32, height: u32) -> Self {
        if !can_move(&commands.commands) {
            return Self::Full;
        }
        Self::fit(content_bounds(&commands.commands), width, height)
    }

    pub fn for_alpha_mask(
        maskee: &CommandList,
        mask: &CommandList,
        width: u32,
        height: u32,
    ) -> Self {
        if !can_move(&maskee.commands) || !can_move(&mask.commands) {
            return Self::Full;
        }
        let bounds = content_bounds(&maskee.commands).intersection(content_bounds(&mask.commands));
        Self::fit(bounds, width, height)
    }

    fn fit(bounds: Bounds, width: u32, height: u32) -> Self {
        let bounds = bounds.intersection(Bounds::from_size(width as f32, height as f32));
        if bounds.x_min >= bounds.x_max || bounds.y_min >= bounds.y_max {
            return Self::Empty;
        }
        let (x, region_width) = fit_axis(bounds.x_min, bounds.x_max, width);
        let (y, region_height) = fit_axis(bounds.y_min, bounds.y_max, height);
        let area = region_width as u64 * region_height as u64;
        if area * 4 > width as u64 * height as u64 * 3 {
            return Self::Full;
        }
        Self::Part(PixelRegion::for_region(x, y, region_width, region_height))
    }
}

fn fit_axis(min: f32, max: f32, size: u32) -> (u32, u32) {
    let min = min.floor() as u32;
    let length = (max.ceil() as u32).min(size) - min;
    let step = match length {
        0..=256 => 64,
        257..=1024 => 128,
        _ => 256,
    };
    let length = length.next_multiple_of(step).min(size);
    (min.min(size - length), length)
}

pub fn move_to_region(commands: CommandList, region: PixelRegion) -> CommandList {
    commands
        .translated(
            Twips::from_pixels_i32(-(region.x_min as i32)),
            Twips::from_pixels_i32(-(region.y_min as i32)),
        )
        .expect("Only movable commands get a partial layer")
}

pub fn region_matrix(region: PixelRegion) -> Matrix {
    Matrix::create_box(
        region.width() as f32,
        region.height() as f32,
        Twips::from_pixels_i32(region.x_min as i32),
        Twips::from_pixels_i32(region.y_min as i32),
    )
}

pub fn is_transparent(color_transform: &ColorTransform) -> bool {
    color_transform.a_multiply <= Fixed8::ZERO && color_transform.a_add <= 0
}

fn can_move(commands: &[Command]) -> bool {
    let is_flat =
        |transform: &Transform| transform.perspective_projection.is_none() && transform.tz == 0.0;
    commands.iter().all(|command| match command {
        Command::RenderBitmap { transform, .. } | Command::RenderShape { transform, .. } => {
            is_flat(transform)
        }
        Command::RenderStage3D { .. } => false,
        Command::RenderAlphaMask {
            maskee_commands,
            mask_commands,
        } => can_move(&maskee_commands.commands) && can_move(&mask_commands.commands),
        Command::Blend(inner, mode) => {
            !matches!(
                mode,
                RenderBlendMode::Shader(_)
                    | RenderBlendMode::Builtin(BlendMode::Alpha | BlendMode::Erase)
            ) && can_move(&inner.commands)
        }
        Command::DrawRect { .. }
        | Command::DrawLine { .. }
        | Command::DrawLineRect { .. }
        | Command::PushMask
        | Command::ActivateMask
        | Command::DeactivateMask
        | Command::PopMask => true,
    })
}

pub fn content_bounds(commands: &[Command]) -> Bounds {
    let mut result = Bounds::EMPTY;
    let mut masker = None;
    let mut clearing_mask = false;
    let mut clips: Vec<Bounds> = vec![];

    for command in commands {
        let bounds = match command {
            Command::PushMask => {
                masker = Some(Bounds::EMPTY);
                continue;
            }
            Command::ActivateMask => {
                let bounds = masker.take().unwrap_or(Bounds::EVERYTHING);
                let clip = clips.last().copied().unwrap_or(Bounds::EVERYTHING);
                clips.push(clip.intersection(bounds));
                continue;
            }
            Command::DeactivateMask => {
                clearing_mask = true;
                continue;
            }
            Command::PopMask => {
                clearing_mask = false;
                clips.pop();
                continue;
            }
            _ if clearing_mask => continue,
            Command::RenderBitmap { transform, .. } | Command::RenderShape { transform, .. }
                if masker.is_none() && is_transparent(&transform.color_transform) =>
            {
                continue;
            }
            Command::RenderBitmap {
                transform, region, ..
            } => Bounds::from_size(region.width() as f32, region.height() as f32)
                .transformed(&transform.matrix),
            Command::RenderStage3D { bitmap, transform } => {
                let texture = &as_texture(bitmap).texture;
                Bounds::from_size(texture.width() as f32, texture.height() as f32)
                    .transformed(&transform.matrix)
            }
            Command::RenderShape { shape, transform } => {
                as_mesh(shape).bounds.transformed(&transform.matrix)
            }
            Command::DrawRect { matrix, .. }
            | Command::DrawLine { matrix, .. }
            | Command::DrawLineRect { matrix, .. } => {
                Bounds::from_size(1.0, 1.0).transformed(matrix)
            }
            Command::RenderAlphaMask {
                maskee_commands,
                mask_commands,
            } => content_bounds(&maskee_commands.commands)
                .intersection(content_bounds(&mask_commands.commands)),
            Command::Blend(inner, _) => content_bounds(&inner.commands),
        };
        if bounds.is_empty() {
            continue;
        }
        if let Some(masker) = &mut masker {
            masker.union(bounds);
        } else {
            let clip = clips.last().copied().unwrap_or(Bounds::EVERYTHING);
            let bounds = bounds.intersection(clip);
            if !bounds.is_empty() {
                result.union(bounds);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_render::commands::CommandHandler;
    use swf::Color;

    fn rect(list: &mut CommandList, x: i32, y: i32, width: f32, height: f32) {
        list.draw_rect(
            Color::RED,
            Matrix::create_box(
                width,
                height,
                Twips::from_pixels_i32(x),
                Twips::from_pixels_i32(y),
            ),
        );
    }

    #[test]
    fn small_content_gets_a_small_region() {
        let mut list = CommandList::new();
        rect(&mut list, 100, 200, 30.0, 70.0);
        assert_eq!(
            LayerArea::for_blend(&list, 1000, 800),
            LayerArea::Part(PixelRegion::for_region(98, 198, 64, 128))
        );
    }

    #[test]
    fn regions_stay_inside_of_the_target() {
        let mut list = CommandList::new();
        rect(&mut list, 990, 790, 300.0, 300.0);
        assert_eq!(
            LayerArea::for_blend(&list, 1000, 800),
            LayerArea::Part(PixelRegion::for_region(936, 736, 64, 64))
        );
        assert_eq!(LayerArea::for_blend(&list, 50, 50), LayerArea::Empty);
    }

    #[test]
    fn large_content_uses_the_whole_target() {
        let mut list = CommandList::new();
        rect(&mut list, -10, -10, 990.0, 790.0);
        assert_eq!(LayerArea::for_blend(&list, 1000, 800), LayerArea::Full);
    }

    #[test]
    fn masks_limit_the_region() {
        let mut list = CommandList::new();
        list.push_mask();
        rect(&mut list, 10, 10, 20.0, 20.0);
        list.activate_mask();
        rect(&mut list, 0, 0, 1000.0, 800.0);
        list.deactivate_mask();
        rect(&mut list, 10, 10, 20.0, 20.0);
        list.pop_mask();
        assert_eq!(
            LayerArea::for_blend(&list, 1000, 800),
            LayerArea::Part(PixelRegion::for_region(8, 8, 64, 64))
        );
        rect(&mut list, 400, 10, 20.0, 20.0);
        assert_eq!(
            LayerArea::for_blend(&list, 1000, 800),
            LayerArea::Part(PixelRegion::for_region(8, 8, 512, 64))
        );
    }

    #[test]
    fn erasing_the_parent_layer_needs_the_whole_target() {
        let mut inner = CommandList::new();
        rect(&mut inner, 10, 10, 20.0, 20.0);
        for (mode, is_full) in [
            (BlendMode::Alpha, true),
            (BlendMode::Erase, true),
            (BlendMode::Multiply, false),
        ] {
            let mut list = CommandList::new();
            list.blend(inner.clone(), RenderBlendMode::Builtin(mode));
            assert_eq!(
                LayerArea::for_blend(&list, 1000, 800) == LayerArea::Full,
                is_full
            );
        }
    }

    #[test]
    fn neighbours_touch_only_when_they_share_pixels() {
        let bounds = |x: f32, width: f32| {
            Bounds::from_size(1.0, 1.0).transformed(&Matrix::create_box(
                width,
                20.0,
                Twips::from_pixels(x as f64),
                Twips::from_pixels(5.0),
            ))
        };
        let tile = bounds(100.0, 40.0);
        assert!(!tile.touches(bounds(140.0, 40.0)));
        assert!(!tile.touches(bounds(60.0, 40.0)));
        assert!(tile.touches(bounds(139.5, 40.0)));
        assert!(tile.touches(bounds(110.0, 5.0)));
        assert!(!bounds(100.0, 40.5).touches(bounds(141.0, 40.0)));
        assert!(bounds(100.0, 40.5).touches(bounds(140.5, 40.0)));
        assert!(tile.touches(Bounds::EVERYTHING));
        assert!(!tile.touches(Bounds::EMPTY));
    }
}
