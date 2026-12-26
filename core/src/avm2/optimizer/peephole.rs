use crate::avm2::op::{Comparison, Op};

use std::cell::Cell;
use std::collections::HashSet;

/// A peephole optimizer to run before type-aware optimizations. This should be
/// called once on the entire code slice.
pub fn preprocess_peephole(ops: &[Cell<Op<'_>>]) {
    for (i, op) in ops.iter().enumerate() {
        match op.get() {
            Op::Jump { offset } if offset == i + 1 => {
                op.set(Op::Nop);
            }
            Op::IfTrue { offset } | Op::IfFalse { offset } if offset == i + 1 => {
                op.set(Op::Pop);
            }
            _ => {}
        }
    }
}

pub fn unused_function_removal_peephole(ops: &[Cell<Op<'_>>], jump_targets: &HashSet<usize>) {
    let mut last_function: Option<&Cell<Op<'_>>> = None;

    for (i, current_op) in ops.iter().enumerate() {
        if jump_targets.contains(&i) {
            last_function = None;
        }

        match current_op.get() {
            Op::NewFunction { .. } => last_function = Some(current_op),
            Op::Pop => {
                if let Some(function) = last_function.take() {
                    function.set(Op::Nop);
                    current_op.set(Op::Nop);
                }
            }
            op if op.is_nop() => {}
            _ => last_function = None,
        }
    }
}

/// A peephole optimizer to run after type-aware optimizations. This should be
/// called on the entire code slice.
///
/// This pass removes `pushscope` ops if the method never reads from the scope
/// stack.
pub fn push_scope_removal_peephole(ops: &[Cell<Op>]) {
    // Determine if this method ever depends on the state of the scope stack.
    for op in ops {
        match op.get() {
            Op::GetScopeObject { .. }
            | Op::SetGlobalSlot { .. }
            | Op::FindProperty { .. }
            | Op::FindPropStrict { .. }
            | Op::NewFunction { .. }
            | Op::NewClass { .. }
            | Op::PopScope => {
                // If it does, we can't perform this optimization.
                return;
            }

            _ => {}
        }
    }

    // If the scope stack is never read from, only written to, we can replace
    // `PushScope` ops with `Pop`.
    for current_op in ops {
        if matches!(
            current_op.get(),
            Op::PushScope {
                input_not_null: true
            }
        ) {
            current_op.set(Op::Pop);
        }
    }
}

/// A peephole optimizer to run after type-aware optimizations, and after the
/// scope removal peephole pass. This should be called on the entire code slice.
///
/// This pass removes redundant push+pop pairs, converts arithmetic ops into
/// their integral versions if possible, and performs other miscellaneous
/// optimizations.
pub fn postprocess_peephole<'gc>(ops: &[Cell<Op<'gc>>], jump_targets: &HashSet<usize>) {
    let mut last_op: Option<&Cell<Op<'gc>>> = None;

    for (i, current_op) in ops.iter().enumerate() {
        if jump_targets.contains(&i) {
            // If this op was a jump target, we don't know what the last op was
            last_op = None;
        }

        if let Some(last_op) = last_op {
            // Optimizations on both the current and the last op
            match (last_op.get(), current_op.get()) {
                (push_op, Op::Pop) if push_op.is_pure_push() => {
                    // Eliminate PushXXX+Pop and GetLocal+Pop
                    last_op.set(Op::Nop);
                    current_op.set(Op::Nop);
                }
                (push_op, Op::PopJump { offset }) if push_op.is_pure_push() => {
                    // PushXXX+PopJump becomes Nop+Jump
                    last_op.set(Op::Nop);
                    current_op.set(Op::Jump { offset });
                }
                (Op::CoerceB, Op::IfTrue { .. } | Op::IfFalse { .. } | Op::Not) => {
                    // Remove CoerceB before IfTrue, IfFalse, and Not
                    last_op.set(Op::Nop);
                }
                (Op::Dup, Op::SetLocal { index }) => {
                    // Dup+SetLocal becomes Nop+StoreLocal
                    last_op.set(Op::Nop);
                    current_op.set(Op::StoreLocal { index });
                }
                (Op::SetLocal { index: index1 }, Op::GetLocal { index: index2 })
                    if index1 == index2 =>
                {
                    // SetLocal+GetLocal becomes Nop+StoreLocal
                    last_op.set(Op::Nop);
                    current_op.set(Op::StoreLocal { index: index1 });
                }
                (
                    Op::Add {
                        inputs_integral: true,
                    },
                    Op::CoerceI,
                ) => {
                    // An integral addition that yields Number on overflow
                    // followed by coerce-to-integer is equivalent to wrapping
                    // integral addition
                    last_op.set(Op::AddI);
                    current_op.set(Op::Nop);
                }
                (
                    Op::Subtract {
                        inputs_integral: true,
                    },
                    Op::CoerceI,
                ) => {
                    // The same is true for subtraction
                    last_op.set(Op::SubtractI);
                    current_op.set(Op::Nop);
                }
                (
                    Op::Add {
                        inputs_integral: true,
                    },
                    Op::Li8 | Op::Li16 | Op::Li32 | Op::Si8 | Op::Si16 | Op::Si32,
                ) => {
                    // See comments above
                    last_op.set(Op::AddI);
                }
                (
                    Op::Subtract {
                        inputs_integral: true,
                    },
                    Op::Li8 | Op::Li16 | Op::Li32 | Op::Si8 | Op::Si16 | Op::Si32,
                ) => {
                    // The same is true for subtraction
                    last_op.set(Op::SubtractI);
                }
                (
                    Op::Add {
                        inputs_integral: true,
                    },
                    Op::SetSlotCoerceI { index },
                ) => {
                    // See comments above
                    last_op.set(Op::AddI);
                    current_op.set(Op::SetSlotNoCoerce { index });
                }
                (
                    Op::Subtract {
                        inputs_integral: true,
                    },
                    Op::SetSlotCoerceI { index },
                ) => {
                    // The same is true for subtraction
                    last_op.set(Op::SubtractI);
                    current_op.set(Op::SetSlotNoCoerce { index });
                }
                _ => {}
            }
        }

        // Don't set last_op to the current_op if the current op does nothing.
        // This allows us to peephole-optimize sequences such as
        // `getlocal0`-`nop`-`pop`, as when the `pop` op is being processed,
        // `last_op` will still be set to the `getlocal0`.
        if !current_op.get().is_nop() {
            last_op = Some(current_op);
        }
    }
}

/// Fuses common op pairs into single ops. This must run after dead store
/// elimination, which does not know about the fused ops.
pub fn fuse_peephole(ops: &[Cell<Op<'_>>], jump_targets: &HashSet<usize>, allow_slot_chains: bool) {
    let mut last_op: Option<&Cell<Op<'_>>> = None;

    for (i, current_op) in ops.iter().enumerate() {
        if jump_targets.contains(&i) {
            last_op = None;
        }

        if let Some(last_op) = last_op
            && let Op::GetSlot { index } = current_op.get()
            && let Ok(slot) = u32::try_from(index)
        {
            let fused = match last_op.get() {
                Op::GetLocal { index: local } => Some(Op::GetLocalSlot { local, slot }),
                Op::GetLocalSlot { local, slot: first } if allow_slot_chains => {
                    Some(Op::GetLocalSlotSlot {
                        local,
                        first,
                        second: slot,
                    })
                }
                _ => None,
            };
            if let Some(fused) = fused {
                last_op.set(Op::Nop);
                current_op.set(fused);
            }
        }

        if !matches!(current_op.get(), Op::Nop) {
            last_op = Some(current_op);
        }
    }
}

fn comparison_of(op: Op<'_>) -> Option<Comparison> {
    match op {
        Op::LessThan => Some(Comparison::LessThan),
        Op::LessEquals => Some(Comparison::LessEquals),
        Op::GreaterThan => Some(Comparison::GreaterThan),
        Op::GreaterEquals => Some(Comparison::GreaterEquals),
        Op::Equals => Some(Comparison::Equals),
        Op::StrictEquals => Some(Comparison::StrictEquals),
        _ => None,
    }
}

fn branch_of(op: Op<'_>) -> Option<(bool, usize)> {
    match op {
        Op::IfTrue { offset } => Some((true, offset)),
        Op::IfFalse { offset } => Some((false, offset)),
        _ => None,
    }
}

pub fn fuse_superinstructions(
    ops: &[Cell<Op<'_>>],
    jump_targets: &HashSet<usize>,
    exception_boundaries: &HashSet<usize>,
) {
    let mut history: Vec<usize> = Vec::with_capacity(4);

    for (i, current_op) in ops.iter().enumerate() {
        if jump_targets.contains(&i) {
            history.clear();
        }

        let current = current_op.get();
        if current.is_nop() {
            continue;
        }

        let previous = |n: usize| -> Option<Op<'_>> {
            history
                .len()
                .checked_sub(n)
                .map(|index| ops[history[index]].get())
        };

        let throwing_allowed = |consumed: usize| -> bool {
            let Some(&first) = history
                .len()
                .checked_sub(consumed)
                .map(|index| &history[index])
            else {
                return false;
            };
            !exception_boundaries
                .iter()
                .any(|&boundary| boundary > first && boundary <= i)
        };

        let mut consumed = 0;
        let mut fused = None;

        if let Some((jump_if, offset)) = branch_of(current) {
            if let (Some(Op::GetLocal { index: local }), Some(Op::PushNull), Some(Op::Equals)) =
                (previous(3), previous(2), previous(1))
            {
                consumed = 3;
                fused = Some(Op::IfLocalNullish {
                    local,
                    jump_if,
                    offset,
                });
            } else if let (Some(Op::PushNull), Some(Op::Equals)) = (previous(2), previous(1)) {
                consumed = 2;
                fused = Some(Op::IfNullish { jump_if, offset });
            } else if let Some(comparison) = previous(1).and_then(comparison_of)
                && (comparison == Comparison::StrictEquals || throwing_allowed(1))
            {
                consumed = 1;
                fused = Some(Op::IfCompare {
                    comparison,
                    jump_if,
                    offset,
                });
            }
        } else if let Some(Op::GetLocal { index }) = previous(1)
            && throwing_allowed(1)
        {
            fused = match current {
                Op::Add { .. } => Some(Op::AddLocal { index }),
                Op::Subtract { .. } => Some(Op::SubtractLocal { index }),
                Op::Multiply => Some(Op::MultiplyLocal { index }),
                _ => None,
            };
            consumed = 1;
        } else if let (Some(Op::GetLocalSlot { local, slot }), Op::SetLocal { index: dest }) =
            (previous(1), current)
            && throwing_allowed(1)
        {
            consumed = 1;
            fused = Some(Op::GetLocalSlotToLocal { local, slot, dest });
        }

        if fused.is_none()
            && let (Some(Op::GetLocal { index: first }), Op::GetLocal { index: second }) =
                (previous(1), current)
        {
            consumed = 1;
            fused = Some(Op::GetLocal2 { first, second });
        }

        if let Some(fused) = fused {
            for _ in 0..consumed {
                let index = history.pop().expect("History should contain consumed ops");
                ops[index].set(Op::Nop);
            }
            current_op.set(fused);
        }

        history.push(i);
        if history.len() > 3 {
            history.remove(0);
        }
    }
}

fn next_non_nop(ops: &[Cell<Op<'_>>], start: usize) -> Option<usize> {
    (start..ops.len()).find(|&index| !ops[index].get().is_nop())
}

pub fn thread_jumps(ops: &[Cell<Op<'_>>], jump_targets: &mut HashSet<usize>) {
    for i in 0..ops.len() {
        if !matches!(ops[i].get(), Op::Dup) {
            continue;
        }
        let Some(j) = next_non_nop(ops, i + 1) else {
            continue;
        };
        let Some(k) = next_non_nop(ops, j + 1) else {
            continue;
        };
        if jump_targets.contains(&j)
            || jump_targets.contains(&k)
            || (i + 1..j).any(|index| jump_targets.contains(&index))
            || (j + 1..k).any(|index| jump_targets.contains(&index))
            || !matches!(ops[k].get(), Op::Pop)
        {
            continue;
        }
        let (jumps_on_true, target) = match ops[j].get() {
            Op::IfTrue { offset } => (true, offset),
            Op::IfFalse { offset } => (false, offset),
            _ => continue,
        };
        let Some(t) = next_non_nop(ops, target) else {
            continue;
        };
        let new_target = match ops[t].get() {
            Op::IfTrue { offset } if jumps_on_true => offset,
            Op::IfFalse { offset } if !jumps_on_true => offset,
            Op::IfTrue { .. } | Op::IfFalse { .. } if t + 1 < ops.len() => t + 1,
            _ => continue,
        };
        ops[i].set(Op::Nop);
        ops[j].set(if jumps_on_true {
            Op::IfTrue { offset: new_target }
        } else {
            Op::IfFalse { offset: new_target }
        });
        ops[k].set(Op::Nop);
        jump_targets.insert(new_target);
    }
}
