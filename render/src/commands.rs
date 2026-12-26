use crate::backend::ShapeHandle;
use crate::bitmap::{BitmapHandle, PixelRegion, PixelSnapping};
use crate::matrix::Matrix;
use crate::pixel_bender::PixelBenderShaderHandle;
use crate::transform::Transform;
use std::sync::Arc;
use swf::{BlendMode, Color, Twips};

pub trait CommandHandler {
    fn render_bitmap(
        &mut self,
        bitmap: BitmapHandle,
        transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
    );
    fn render_stage3d(&mut self, bitmap: BitmapHandle, transform: Transform);
    fn render_shape(&mut self, shape: ShapeHandle, transform: Transform);
    fn render_alpha_mask(&mut self, maskee_commands: CommandList, mask_commands: CommandList);
    fn draw_rect(&mut self, color: Color, matrix: Matrix);
    fn draw_line(&mut self, color: Color, matrix: Matrix);
    fn draw_line_rect(&mut self, color: Color, matrix: Matrix);
    fn push_mask(&mut self);
    fn activate_mask(&mut self);
    fn deactivate_mask(&mut self);
    fn pop_mask(&mut self);

    fn blend(&mut self, commands: CommandList, blend_mode: RenderBlendMode);
}

/// Holds either a normal BlendMode, or the shader for BlendMode.SHADER.
///
/// We cannot store the `PixelBenderShaderHandle` directly in `ExtendedBlendMode`,
/// since we need to remember the shader even if the blend mode is changed
/// to something else (so that the shader will still be used if we switch back)
#[derive(Debug, Clone)]
pub enum RenderBlendMode {
    Builtin(BlendMode),
    Shader(PixelBenderShaderHandle),
}

#[derive(Debug, Default, Clone)]
pub struct CommandList {
    pub commands: Vec<Command>,

    /// The number of mask regions in the process of being drawn.
    /// This is used to discard drawing commands of nested maskers, which Flash does not support.
    maskers_in_progress: u32,
}

impl CommandList {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn translated(self, dx: Twips, dy: Twips) -> Option<Self> {
        let offset = |matrix: &mut Matrix| {
            matrix.tx += dx;
            matrix.ty += dy;
        };
        let mut commands = Vec::with_capacity(self.commands.len());
        for command in self.commands {
            commands.push(match command {
                Command::RenderBitmap {
                    bitmap,
                    mut transform,
                    smoothing,
                    pixel_snapping,
                    region,
                } => {
                    if transform.perspective_projection.is_some() {
                        return None;
                    }
                    offset(&mut transform.matrix);
                    Command::RenderBitmap {
                        bitmap,
                        transform,
                        smoothing,
                        pixel_snapping,
                        region,
                    }
                }
                Command::RenderShape {
                    shape,
                    mut transform,
                } => {
                    if transform.perspective_projection.is_some() {
                        return None;
                    }
                    offset(&mut transform.matrix);
                    Command::RenderShape { shape, transform }
                }
                Command::RenderStage3D { .. } => return None,
                Command::RenderAlphaMask {
                    maskee_commands,
                    mask_commands,
                } => Command::RenderAlphaMask {
                    maskee_commands: maskee_commands.translated(dx, dy)?,
                    mask_commands: mask_commands.translated(dx, dy)?,
                },
                Command::DrawRect { color, mut matrix } => {
                    offset(&mut matrix);
                    Command::DrawRect { color, matrix }
                }
                Command::DrawLine { color, mut matrix } => {
                    offset(&mut matrix);
                    Command::DrawLine { color, matrix }
                }
                Command::DrawLineRect { color, mut matrix } => {
                    offset(&mut matrix);
                    Command::DrawLineRect { color, matrix }
                }
                Command::Blend(commands, mode) => {
                    Command::Blend(commands.translated(dx, dy)?, mode)
                }
                command @ (Command::PushMask
                | Command::ActivateMask
                | Command::DeactivateMask
                | Command::PopMask) => command,
            });
        }
        Some(Self {
            commands,
            maskers_in_progress: self.maskers_in_progress,
        })
    }

    pub fn execute(self, handler: &mut impl CommandHandler) {
        for command in self.commands {
            match command {
                Command::RenderBitmap {
                    bitmap,
                    transform,
                    smoothing,
                    pixel_snapping,
                    region,
                } => handler.render_bitmap(bitmap, transform, smoothing, pixel_snapping, region),
                Command::RenderShape { shape, transform } => handler.render_shape(shape, transform),
                Command::RenderStage3D { bitmap, transform } => {
                    handler.render_stage3d(bitmap, transform)
                }
                Command::DrawRect { color, matrix } => handler.draw_rect(color, matrix),
                Command::DrawLine { color, matrix } => handler.draw_line(color, matrix),
                Command::DrawLineRect { color, matrix } => handler.draw_line_rect(color, matrix),
                Command::PushMask => handler.push_mask(),
                Command::ActivateMask => handler.activate_mask(),
                Command::DeactivateMask => handler.deactivate_mask(),
                Command::PopMask => handler.pop_mask(),
                Command::Blend(commands, blend_mode) => handler.blend(commands, blend_mode),
                Command::RenderAlphaMask {
                    maskee_commands,
                    mask_commands,
                } => handler.render_alpha_mask(maskee_commands, mask_commands),
            }
        }
    }

    pub fn drawing_mask(&self) -> bool {
        self.maskers_in_progress > 0
    }

    pub fn contains_blend(&self) -> bool {
        self.commands
            .iter()
            .any(|command| matches!(command, Command::Blend(..)))
    }

    pub fn draws_same_as(&self, other: &Self) -> bool {
        self.commands.len() == other.commands.len()
            && self
                .commands
                .iter()
                .zip(&other.commands)
                .all(|(a, b)| a.draws_same_as(b))
    }

    pub fn append(&mut self, other: CommandList) {
        if self.maskers_in_progress <= 1 {
            self.commands.extend(other.commands);
        }
    }
}

impl CommandHandler for CommandList {
    #[inline]
    fn render_bitmap(
        &mut self,
        bitmap: BitmapHandle,
        transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
    ) {
        if self.maskers_in_progress <= 1 {
            self.commands.push(Command::RenderBitmap {
                bitmap,
                transform,
                smoothing,
                pixel_snapping,
                region,
            });
        }
    }

    #[inline]
    fn render_stage3d(&mut self, bitmap: BitmapHandle, transform: Transform) {
        if self.maskers_in_progress <= 1 {
            self.commands
                .push(Command::RenderStage3D { bitmap, transform });
        }
    }

    #[inline]
    fn render_shape(&mut self, shape: ShapeHandle, transform: Transform) {
        if self.maskers_in_progress <= 1 {
            self.commands
                .push(Command::RenderShape { shape, transform });
        }
    }

    fn render_alpha_mask(&mut self, maskee_commands: CommandList, mask_commands: CommandList) {
        if self.maskers_in_progress <= 1 {
            self.commands.push(Command::RenderAlphaMask {
                maskee_commands,
                mask_commands,
            });
        }
    }

    #[inline]
    fn draw_rect(&mut self, color: Color, matrix: Matrix) {
        if self.maskers_in_progress <= 1 {
            self.commands.push(Command::DrawRect { color, matrix });
        }
    }

    #[inline]
    fn draw_line(&mut self, color: Color, matrix: Matrix) {
        if self.maskers_in_progress <= 1 {
            self.commands.push(Command::DrawLine { color, matrix });
        }
    }

    #[inline]
    fn draw_line_rect(&mut self, color: Color, matrix: Matrix) {
        if self.maskers_in_progress <= 1 {
            self.commands.push(Command::DrawLineRect { color, matrix });
        }
    }

    #[inline]
    fn push_mask(&mut self) {
        if self.maskers_in_progress == 0 {
            self.commands.push(Command::PushMask);
        }
        self.maskers_in_progress += 1;
    }

    #[inline]
    fn activate_mask(&mut self) {
        self.maskers_in_progress -= 1;
        if self.maskers_in_progress == 0 {
            self.commands.push(Command::ActivateMask);
        }
    }

    #[inline]
    fn deactivate_mask(&mut self) {
        if self.maskers_in_progress == 0 {
            self.commands.push(Command::DeactivateMask);
        }
        self.maskers_in_progress += 1;
    }

    #[inline]
    fn pop_mask(&mut self) {
        self.maskers_in_progress -= 1;
        if self.maskers_in_progress == 0 {
            self.commands.push(Command::PopMask);
        }
    }

    #[inline]
    fn blend(&mut self, commands: CommandList, blend_mode: RenderBlendMode) {
        if self.maskers_in_progress <= 1 {
            self.commands.push(Command::Blend(commands, blend_mode));
        }
    }
}

#[derive(Debug, Clone)]
pub enum Command {
    RenderBitmap {
        bitmap: BitmapHandle,
        transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
    },
    RenderStage3D {
        bitmap: BitmapHandle,
        transform: Transform,
    },
    RenderShape {
        shape: ShapeHandle,
        transform: Transform,
    },
    RenderAlphaMask {
        maskee_commands: CommandList,
        mask_commands: CommandList,
    },
    DrawRect {
        color: Color,
        matrix: Matrix,
    },
    DrawLine {
        color: Color,
        matrix: Matrix,
    },
    DrawLineRect {
        color: Color,
        matrix: Matrix,
    },
    PushMask,
    ActivateMask,
    DeactivateMask,
    PopMask,
    Blend(CommandList, RenderBlendMode),
}

impl Command {
    fn draws_same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::RenderBitmap {
                    bitmap,
                    transform,
                    smoothing,
                    pixel_snapping,
                    region,
                },
                Self::RenderBitmap {
                    bitmap: other_bitmap,
                    transform: other_transform,
                    smoothing: other_smoothing,
                    pixel_snapping: other_pixel_snapping,
                    region: other_region,
                },
            ) => {
                bitmap == other_bitmap
                    && transform == other_transform
                    && smoothing == other_smoothing
                    && pixel_snapping == other_pixel_snapping
                    && region == other_region
            }
            (
                Self::RenderShape { shape, transform },
                Self::RenderShape {
                    shape: other_shape,
                    transform: other_transform,
                },
            ) => Arc::ptr_eq(&shape.0, &other_shape.0) && transform == other_transform,
            (
                Self::RenderAlphaMask {
                    maskee_commands,
                    mask_commands,
                },
                Self::RenderAlphaMask {
                    maskee_commands: other_maskee_commands,
                    mask_commands: other_mask_commands,
                },
            ) => {
                maskee_commands.draws_same_as(other_maskee_commands)
                    && mask_commands.draws_same_as(other_mask_commands)
            }
            (
                Self::DrawRect { color, matrix },
                Self::DrawRect {
                    color: other_color,
                    matrix: other_matrix,
                },
            )
            | (
                Self::DrawLine { color, matrix },
                Self::DrawLine {
                    color: other_color,
                    matrix: other_matrix,
                },
            )
            | (
                Self::DrawLineRect { color, matrix },
                Self::DrawLineRect {
                    color: other_color,
                    matrix: other_matrix,
                },
            ) => color == other_color && matrix == other_matrix,
            (Self::PushMask, Self::PushMask)
            | (Self::ActivateMask, Self::ActivateMask)
            | (Self::DeactivateMask, Self::DeactivateMask)
            | (Self::PopMask, Self::PopMask) => true,
            (
                Self::Blend(commands, RenderBlendMode::Builtin(mode)),
                Self::Blend(other_commands, RenderBlendMode::Builtin(other_mode)),
            ) => mode == other_mode && commands.draws_same_as(other_commands),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::ShapeHandleImpl;
    use crate::bitmap::BitmapHandleImpl;

    #[derive(Debug)]
    struct Handle(#[expect(dead_code)] u8);

    impl BitmapHandleImpl for Handle {}
    impl ShapeHandleImpl for Handle {}

    fn transform(x: i32) -> Transform {
        Transform {
            matrix: Matrix::translate(Twips::new(x), Twips::ZERO),
            ..Default::default()
        }
    }

    fn frame(bitmap: &BitmapHandle, shape: &ShapeHandle, x: i32, mode: BlendMode) -> CommandList {
        let mut inner = CommandList::new();
        inner.render_shape(shape.clone(), transform(x));
        let mut list = CommandList::new();
        list.push_mask();
        list.draw_rect(Color::WHITE, Matrix::IDENTITY);
        list.activate_mask();
        list.render_bitmap(
            bitmap.clone(),
            transform(0),
            true,
            PixelSnapping::Auto,
            PixelRegion::for_whole_size(4, 4),
        );
        list.deactivate_mask();
        list.pop_mask();
        list.blend(inner, RenderBlendMode::Builtin(mode));
        list
    }

    #[test]
    fn only_identical_frames_draw_the_same() {
        let bitmap = BitmapHandle(Arc::new(Handle(0)));
        let shape = ShapeHandle(Arc::new(Handle(1)));
        let first = frame(&bitmap, &shape, 0, BlendMode::Normal);
        assert!(first.draws_same_as(&frame(&bitmap, &shape, 0, BlendMode::Normal)));
        assert!(!first.draws_same_as(&frame(&bitmap, &shape, 1, BlendMode::Normal)));
        assert!(!first.draws_same_as(&frame(&bitmap, &shape, 0, BlendMode::Add)));
        let other_bitmap = BitmapHandle(Arc::new(Handle(0)));
        assert!(!first.draws_same_as(&frame(&other_bitmap, &shape, 0, BlendMode::Normal)));
        let other_shape = ShapeHandle(Arc::new(Handle(1)));
        assert!(!first.draws_same_as(&frame(&bitmap, &other_shape, 0, BlendMode::Normal)));
        assert!(!first.draws_same_as(&CommandList::new()));
    }

    #[test]
    fn stage3d_frames_never_draw_the_same() {
        let bitmap = BitmapHandle(Arc::new(Handle(0)));
        let mut list = CommandList::new();
        list.render_stage3d(bitmap, transform(0));
        assert!(!list.draws_same_as(&list));
    }
}
