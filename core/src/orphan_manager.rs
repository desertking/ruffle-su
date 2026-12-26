//! Special handling for AVM2 orphan objects

use crate::context::UpdateContext;
use crate::display_object::{DisplayObject, DisplayObjectWeak, TDisplayObject, orphan_wake_epoch};
use gc_arena::{Collect, Mutation};
use std::rc::Rc;

/// The list of 'orphan' objects - these objects have no parent,
/// so we need to manually run their frames in `run_all_phases_avm2` to match
/// Flash's behavior. Clips are added to this list with `add_orphan_movie`.
/// and are removed automatically by `cleanup_dead_orphans`.
///
/// We store `DisplayObjectWeak`, since we don't want to keep these objects
/// alive if they would otherwise be garbage-collected. The movie will
/// stop ticking whenever garbage collection runs if there are no more
/// strong references around (this matches Flash's behavior).
#[derive(Collect)]
#[collect(no_drop)]
pub struct OrphanManager<'gc> {
    active: Rc<Vec<Orphan<'gc>>>,
    parked: Vec<Orphan<'gc>>,
    next_order: u64,
    seen_wake_epoch: u64,
    unpark_count: u64,
    purge_cursor: usize,
}

#[derive(Clone, Copy, Collect)]
#[collect(no_drop)]
struct Orphan<'gc> {
    order: u64,
    object: DisplayObjectWeak<'gc>,
}

const PARKED_PURGE_STEP: usize = 8;

impl<'gc> OrphanManager<'gc> {
    /// Adds a `MovieClip` to the orphan list. In AVM2, movies advance their
    /// frames even when they are not on a display list. Unfortunately,
    /// multiple SWFS rely on this behavior, so we need to match Flash's
    /// behavior. This should not be called manually - `movie_clip` will
    /// call it when necessary.
    pub fn add_orphan_obj(&mut self, dobj: DisplayObject<'gc>) {
        if dobj.base().orphan_listed() {
            return;
        }
        dobj.base().set_orphan_listed(true);
        let order = self.next_order;
        self.next_order += 1;
        Rc::make_mut(&mut self.active).push(Orphan {
            order,
            object: dobj.downgrade(),
        });
    }

    pub fn each_orphan_obj(
        context: &mut UpdateContext<'gc>,
        mut f: impl FnMut(DisplayObject<'gc>, &mut UpdateContext<'gc>),
    ) {
        let mc = context.gc();
        context.orphan_manager.unpark_woken(mc);

        // Clone the Rc before iterating over it. Any modifications must go through
        // `Rc::make_mut`, which will leave this `Rc` unmodified.
        // This ensures that any orphan additions/removals done by `f` will not affect
        // the iteration in this method.
        let mut orphans = context.orphan_manager.active.clone();
        let end_order = context.orphan_manager.next_order;
        let mut unpark_count = context.orphan_manager.unpark_count;
        let mut index = 0;

        while let Some(orphan) = orphans.get(index).copied() {
            index += 1;
            if let Some(dobj) = valid_orphan(orphan.object, mc) {
                f(dobj, context);
            }

            context.orphan_manager.unpark_woken(mc);
            if context.orphan_manager.unpark_count != unpark_count {
                unpark_count = context.orphan_manager.unpark_count;
                let mut rest = orphans[index..].to_vec();
                rest.extend(
                    context
                        .orphan_manager
                        .active
                        .iter()
                        .filter(|o| o.order > orphan.order && o.order < end_order),
                );
                rest.sort_by_key(|o| o.order);
                rest.dedup_by_key(|o| o.order);
                orphans = Rc::new(rest);
                index = 0;
            }
        }
    }

    fn unpark_woken(&mut self, mc: &Mutation<'gc>) {
        let epoch = orphan_wake_epoch();
        if self.seen_wake_epoch == epoch {
            return;
        }
        self.seen_wake_epoch = epoch;

        let mut woken = Vec::new();
        self.parked.retain(|orphan| {
            let Some(dobj) = orphan.object.upgrade(mc) else {
                return false;
            };
            if dobj.base().timeline_idle() && dobj.parent().is_none() {
                return true;
            }
            dobj.base().set_orphan_parked(false);
            woken.push(*orphan);
            false
        });

        if !woken.is_empty() {
            let active = Rc::make_mut(&mut self.active);
            active.append(&mut woken);
            active.sort_by_key(|o| o.order);
            self.unpark_count += 1;
        }
    }

    fn purge_parked(&mut self, mc: &Mutation<'gc>) {
        for _ in 0..PARKED_PURGE_STEP.min(self.parked.len()) {
            if self.purge_cursor >= self.parked.len() {
                self.purge_cursor = 0;
            }
            let Some(orphan) = self.parked.get(self.purge_cursor) else {
                return;
            };
            if orphan.object.upgrade(mc).is_some() {
                self.purge_cursor += 1;
            } else {
                self.parked.swap_remove(self.purge_cursor);
            }
        }
    }

    /// Called at the end of `run_all_phases_avm2` - removes any movies
    /// that have been garbage collected, or are no longer orphans
    /// (they've since acquired a parent).
    pub fn cleanup_dead_orphans(&mut self, mc: &Mutation<'gc>) {
        self.unpark_woken(mc);
        self.purge_parked(mc);

        if self.active.is_empty() {
            return;
        }

        let parked = &mut self.parked;
        Rc::make_mut(&mut self.active).retain(|orphan| {
            let Some(dobj) = orphan.object.upgrade(mc) else {
                return false;
            };
            let base = dobj.base();
            // All clips that become orphaned (have their parent removed, or start out with no parent)
            // get added to the orphan list. However, there's a distinction between clips
            // that are removed from a RemoveObject tag, and clips that are removed from ActionScript.
            //
            // Clips removed from a RemoveObject tag only stay on the orphan list until the end
            // of the frame - this lets them run a framescript (with 'this.parent == null')
            // before they're removed. After that, they're removed from the orphan list,
            // and will not be run in any way.
            //
            // Clips removed from ActionScript stay on the orphan list, and will be run
            // indefinitely (if there are no remaining strong references, they will eventually
            // be garbage collected).
            //
            // To detect this, we check 'placed_by_avm2_script'. This flag get set to 'true'
            // for objects constructed from ActionScript, and for objects moved around
            // in the timeline (add/remove child, swap depths) by ActionScript. A
            // RemoveObject tag will only affect objects instantiated by the timeline,
            // which have not been moved in the displaylist by ActionScript. Therefore,
            // any orphan we see that has 'placed_by_avm2_script()' should stay on the orphan
            // list, because it was not removed by a RemoveObject tag.
            if dobj.parent().is_some() || !dobj.placed_by_avm2_script() {
                base.set_orphan_listed(false);
                return false;
            }

            if base.timeline_idle() {
                base.set_orphan_parked(true);
                parked.push(*orphan);
                return false;
            }
            true
        });
    }
}

impl Default for OrphanManager<'_> {
    fn default() -> Self {
        Self {
            active: Rc::new(Vec::new()),
            parked: Vec::new(),
            next_order: 0,
            seen_wake_epoch: 0,
            unpark_count: 0,
            purge_cursor: 0,
        }
    }
}

/// If the provided `DisplayObjectWeak` should have frames run, returns
/// Some(clip) with an upgraded `MovieClip`.
/// If this returns `None`, the entry should be removed from the orphan list.
fn valid_orphan<'gc>(
    dobj: DisplayObjectWeak<'gc>,
    mc: &Mutation<'gc>,
) -> Option<DisplayObject<'gc>> {
    dobj.upgrade(mc).filter(|dobj| dobj.parent().is_none())
}
