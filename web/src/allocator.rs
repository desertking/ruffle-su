use core::alloc::Layout;
use core::arch::wasm32::{memory_grow, memory_size};
use core::ptr::NonNull;
use talc::base::Talc;
use talc::base::binning::Binning;
use talc::cell::TalcSyncCell;
use talc::wasm::WasmBinning;

const PAGE_SIZE: usize = 64 * 1024;
const MIN_GROW_PAGES: usize = 64;

#[derive(Debug, Default)]
pub struct GeometricGrow {
    end: Option<NonNull<u8>>,
}

unsafe impl talc::source::Source for GeometricGrow {
    fn acquire<B: Binning>(talc: &mut Talc<Self, B>, layout: Layout) -> Result<(), ()> {
        let required = layout.size() + layout.align() + 256;
        let required_pages = required.div_ceil(PAGE_SIZE);
        let current_pages = memory_size::<0>();
        let preferred = (current_pages / 8).max(MIN_GROW_PAGES).max(required_pages);

        let (prev_pages, grown) = match memory_grow::<0>(preferred) {
            usize::MAX => match memory_grow::<0>(required_pages) {
                usize::MAX => return Err(()),
                prev => (prev, required_pages),
            },
            prev => (prev, preferred),
        };

        let new_base = (prev_pages * PAGE_SIZE) as *mut u8;
        let new_bytes = grown * PAGE_SIZE;
        let new_end = new_base.wrapping_add(new_bytes);

        if let Some(old_end) = talc.source.end.take()
            && old_end.as_ptr() == new_base
        {
            talc.source.end = Some(unsafe { talc.extend(old_end, new_end) });
            return Ok(());
        }

        talc.source.end = unsafe { talc.claim(new_base, new_bytes) };
        Ok(())
    }
}

pub type Allocator = TalcSyncCell<GeometricGrow, WasmBinning>;

pub const fn new_allocator() -> Allocator {
    TalcSyncCell::new_wasm(GeometricGrow { end: None })
}
