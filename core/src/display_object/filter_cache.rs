use fnv::{FnvHashMap, FnvHashSet, FnvHasher};
use gc_arena::Collect;
use ruffle_render::backend::BitmapCacheEntry;
use ruffle_render::bitmap::{BitmapHandle, BitmapInfo};
use ruffle_render::commands::{Command, CommandList, RenderBlendMode};
use ruffle_render::filters::Filter;
use ruffle_render::matrix::Matrix;
use ruffle_render::quality::StageQuality;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use swf::Color;

const MAX_ENTRIES: usize = 256;
const MAX_TOTAL_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_BITMAP_PIXELS: u64 = 256 * 1024;
const MAX_COMMANDS: usize = 256;
const MAX_SEEN: usize = 4096;
const MAX_IDLE_FRAMES: u64 = 600;

#[derive(Clone, Debug)]
pub struct FilteredContent {
    pub commands: CommandList,
    pub filters: Vec<Filter>,
    pub clear: Color,
    pub width: u32,
    pub height: u32,
    pub quality: StageQuality,
}

impl FilteredContent {
    pub fn into_draw(self, handle: BitmapHandle) -> BitmapCacheEntry {
        BitmapCacheEntry {
            handle,
            commands: self.commands,
            clear: self.clear,
            filters: self.filters,
        }
    }

    fn key(&self) -> Option<u64> {
        let cacheable = !self.filters.is_empty()
            && u64::from(self.width) * u64::from(self.height) <= MAX_BITMAP_PIXELS
            && !self.filters.iter().any(|filter| {
                matches!(
                    filter,
                    Filter::DisplacementMapFilter(_) | Filter::ShaderFilter(_)
                )
            });
        if !cacheable {
            return None;
        }
        let mut hasher = FnvHasher::default();
        (self.width, self.height, self.filters.len()).hash(&mut hasher);
        let mut budget = MAX_COMMANDS;
        hash_commands(&self.commands, &mut hasher, &mut budget)?;
        Some(hasher.finish())
    }

    fn draws_same_as(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.clear == other.clear
            && self.quality == other.quality
            && self.filters == other.filters
            && same_commands(&self.commands, &other.commands)
    }
}

fn hash_matrix(matrix: &Matrix, hasher: &mut FnvHasher) {
    for value in [matrix.a, matrix.b, matrix.c, matrix.d] {
        hasher.write_u32((value + 0.0).to_bits());
    }
    hasher.write_i32(matrix.tx.get());
    hasher.write_i32(matrix.ty.get());
}

fn hash_commands(list: &CommandList, hasher: &mut FnvHasher, budget: &mut usize) -> Option<()> {
    *budget = budget.checked_sub(list.commands.len())?;
    for command in &list.commands {
        std::mem::discriminant(command).hash(hasher);
        match command {
            Command::RenderShape { shape, transform } => {
                hasher.write_usize(Arc::as_ptr(&shape.0).cast::<()>().addr());
                hash_matrix(&transform.matrix, hasher);
            }
            Command::DrawRect { matrix, .. }
            | Command::DrawLine { matrix, .. }
            | Command::DrawLineRect { matrix, .. } => hash_matrix(matrix, hasher),
            Command::PushMask
            | Command::ActivateMask
            | Command::DeactivateMask
            | Command::PopMask => {}
            Command::Blend(commands, RenderBlendMode::Builtin(_)) => {
                hash_commands(commands, hasher, budget)?;
            }
            Command::Blend(_, RenderBlendMode::Shader(_))
            | Command::RenderBitmap { .. }
            | Command::RenderStage3D { .. }
            | Command::RenderAlphaMask { .. } => return None,
        }
    }
    Some(())
}

fn same_commands(a: &CommandList, b: &CommandList) -> bool {
    a.commands.len() == b.commands.len()
        && a.commands
            .iter()
            .zip(&b.commands)
            .all(|(a, b)| same_command(a, b))
}

fn same_command(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (
            Command::RenderShape {
                shape: a,
                transform: a_transform,
            },
            Command::RenderShape {
                shape: b,
                transform: b_transform,
            },
        ) => Arc::ptr_eq(&a.0, &b.0) && a_transform == b_transform,
        (
            Command::DrawRect {
                color: a,
                matrix: a_matrix,
            },
            Command::DrawRect {
                color: b,
                matrix: b_matrix,
            },
        )
        | (
            Command::DrawLine {
                color: a,
                matrix: a_matrix,
            },
            Command::DrawLine {
                color: b,
                matrix: b_matrix,
            },
        )
        | (
            Command::DrawLineRect {
                color: a,
                matrix: a_matrix,
            },
            Command::DrawLineRect {
                color: b,
                matrix: b_matrix,
            },
        ) => a == b && a_matrix == b_matrix,
        (Command::PushMask, Command::PushMask)
        | (Command::ActivateMask, Command::ActivateMask)
        | (Command::DeactivateMask, Command::DeactivateMask)
        | (Command::PopMask, Command::PopMask) => true,
        (
            Command::Blend(a, RenderBlendMode::Builtin(a_mode)),
            Command::Blend(b, RenderBlendMode::Builtin(b_mode)),
        ) => a_mode == b_mode && same_commands(a, b),
        _ => false,
    }
}

pub enum Lookup {
    Hit(BitmapInfo),
    Store(u64),
    Skip,
}

struct Entry {
    content: FilteredContent,
    bitmap: BitmapInfo,
    last_use: u64,
}

impl Entry {
    fn pixels(&self) -> u64 {
        u64::from(self.bitmap.width) * u64::from(self.bitmap.height)
    }
}

#[derive(Collect, Default)]
#[collect(require_static)]
pub struct FilterCache {
    entries: FnvHashMap<u64, Entry>,
    seen: FnvHashSet<u64>,
    pixels: u64,
    frame: u64,
    volatile_draws: u64,
}

impl FilterCache {
    pub fn mark_volatile(&mut self) {
        self.volatile_draws += 1;
    }

    pub fn volatile_draws(&self) -> u64 {
        self.volatile_draws
    }

    pub fn lookup(&mut self, content: &FilteredContent) -> Lookup {
        let Some(key) = content.key() else {
            return Lookup::Skip;
        };
        if let Some(entry) = self.entries.get_mut(&key)
            && entry.content.draws_same_as(content)
        {
            entry.last_use = self.frame;
            return Lookup::Hit(entry.bitmap.clone());
        }
        if self.seen.len() >= MAX_SEEN {
            self.seen.clear();
        }
        if self.seen.insert(key) {
            Lookup::Skip
        } else {
            Lookup::Store(key)
        }
    }

    pub fn store(&mut self, key: u64, content: FilteredContent, bitmap: BitmapInfo) {
        let entry = Entry {
            content,
            bitmap,
            last_use: self.frame,
        };
        self.pixels += entry.pixels();
        if let Some(old) = self.entries.insert(key, entry) {
            self.pixels -= old.pixels();
        }
        while self.entries.len() > MAX_ENTRIES || self.pixels > MAX_TOTAL_PIXELS {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(other, _)| **other != key)
                .min_by_key(|(_, entry)| entry.last_use)
                .map(|(key, _)| *key)
            else {
                break;
            };
            self.remove(oldest);
        }
    }

    pub fn sweep(&mut self) {
        self.frame += 1;
        if self.frame.is_multiple_of(MAX_IDLE_FRAMES) {
            let oldest = self.frame - MAX_IDLE_FRAMES;
            self.entries.retain(|_, entry| entry.last_use >= oldest);
            self.pixels = self.entries.values().map(Entry::pixels).sum();
            self.seen.clear();
        }
    }

    fn remove(&mut self, key: u64) {
        if let Some(old) = self.entries.remove(&key) {
            self.pixels -= old.pixels();
            self.seen.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_render::backend::{ShapeHandle, ShapeHandleImpl};
    use ruffle_render::bitmap::{BitmapHandle, BitmapHandleImpl, PixelRegion, PixelSnapping};
    use ruffle_render::commands::CommandHandler;
    use ruffle_render::transform::Transform;
    use swf::{BlurFilter, Fixed16, Twips};

    #[derive(Debug)]
    struct Handle(#[expect(dead_code)] u8);

    impl BitmapHandleImpl for Handle {}
    impl ShapeHandleImpl for Handle {}

    fn shape() -> ShapeHandle {
        ShapeHandle(Arc::new(Handle(0)))
    }

    fn bitmap(size: u32) -> BitmapInfo {
        BitmapInfo {
            handle: BitmapHandle(Arc::new(Handle(0))),
            width: size,
            height: size,
        }
    }

    fn content(shape: &ShapeHandle, x: i32, size: u32) -> FilteredContent {
        let mut commands = CommandList::new();
        commands.render_shape(
            shape.clone(),
            Transform {
                matrix: Matrix::translate(Twips::new(x), Twips::ZERO),
                ..Default::default()
            },
        );
        FilteredContent {
            commands,
            filters: vec![Filter::BlurFilter(BlurFilter {
                blur_x: Fixed16::from_f32(4.0),
                blur_y: Fixed16::from_f32(4.0),
                flags: swf::BlurFilterFlags::from_passes(3),
            })],
            clear: Color::TRANSPARENT,
            width: size,
            height: size,
            quality: StageQuality::High,
        }
    }

    fn store(cache: &mut FilterCache, make: impl Fn() -> FilteredContent) -> BitmapInfo {
        assert!(matches!(cache.lookup(&make()), Lookup::Skip));
        let Lookup::Store(key) = cache.lookup(&make()) else {
            panic!("Repeated content must be stored");
        };
        let content = make();
        let bitmap = bitmap(content.width);
        cache.store(key, content, bitmap.clone());
        bitmap
    }

    fn hit(cache: &mut FilterCache, content: &FilteredContent) -> Option<BitmapHandle> {
        match cache.lookup(content) {
            Lookup::Hit(bitmap) => Some(bitmap.handle),
            _ => None,
        }
    }

    #[test]
    fn only_identical_content_is_shared() {
        let mut cache = FilterCache::default();
        let shape = shape();
        let bitmap = store(&mut cache, || content(&shape, 5, 32));
        assert_eq!(
            hit(&mut cache, &content(&shape, 5, 32)),
            Some(bitmap.handle)
        );
        assert_eq!(hit(&mut cache, &content(&shape, 6, 32)), None);
        assert_eq!(hit(&mut cache, &content(&shape, 5, 33)), None);
        assert_eq!(hit(&mut cache, &content(&self::shape(), 5, 32)), None);

        let mut other = content(&shape, 5, 32);
        other.clear = Color::WHITE;
        assert_eq!(hit(&mut cache, &other), None);
        let mut other = content(&shape, 5, 32);
        other.quality = StageQuality::Low;
        assert_eq!(hit(&mut cache, &other), None);
        let mut other = content(&shape, 5, 32);
        other.filters = vec![Filter::BlurFilter(BlurFilter {
            blur_x: Fixed16::from_f32(8.0),
            blur_y: Fixed16::from_f32(4.0),
            flags: swf::BlurFilterFlags::from_passes(3),
        })];
        assert_eq!(hit(&mut cache, &other), None);
    }

    #[test]
    fn changeable_content_is_never_shared() {
        let mut cache = FilterCache::default();
        let shape = shape();
        let bitmap = bitmap(4);
        for _ in 0..3 {
            let mut with_bitmap = content(&shape, 0, 32);
            with_bitmap.commands.render_bitmap(
                bitmap.handle.clone(),
                Transform::default(),
                true,
                PixelSnapping::Auto,
                PixelRegion::for_whole_size(4, 4),
            );
            assert!(matches!(cache.lookup(&with_bitmap), Lookup::Skip));
            let mut unfiltered = content(&shape, 0, 32);
            unfiltered.filters.clear();
            assert!(matches!(cache.lookup(&unfiltered), Lookup::Skip));
            assert!(matches!(
                cache.lookup(&content(&shape, 0, 1024)),
                Lookup::Skip
            ));
        }
    }

    #[test]
    fn memory_is_bounded() {
        let mut cache = FilterCache::default();
        let shape = shape();
        for x in 0..40 {
            store(&mut cache, || content(&shape, x, 512));
            cache.sweep();
        }
        assert_eq!(cache.entries.len(), 16);
        assert_eq!(cache.pixels, MAX_TOTAL_PIXELS);
        assert_eq!(hit(&mut cache, &content(&shape, 0, 512)), None);
        assert!(hit(&mut cache, &content(&shape, 39, 512)).is_some());
        for _ in 0..2 * MAX_IDLE_FRAMES {
            cache.sweep();
        }
        assert!(cache.entries.is_empty());
        assert_eq!(cache.pixels, 0);
    }
}
