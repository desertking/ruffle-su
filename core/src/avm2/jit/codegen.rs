use super::analysis::{Analysis, Ty};
use super::wasm::*;
use crate::avm2::op::Op;
use std::cell::Cell;

pub(super) struct Layout {
    slot_base: u32,
    pc: u32,
    budget: u32,
}

impl Layout {
    fn slot(&self, k: usize) -> u32 {
        self.slot_base + k as u32
    }
}

pub(super) fn emit_truthy(c: &mut Code, local: u32, ty: Ty) -> Option<()> {
    if !ty.numeric() {
        return None;
    }
    c.truthy(local);
    Some(())
}

pub(super) fn generate(
    ops: &[Op<'_>],
    an: &Analysis,
    num_params: u32,
    num_locals: u32,
    max_stack: u32,
    progress: &Cell<usize>,
) -> Option<Vec<u8>> {
    let wasm_params = num_params + 1;
    let extra_locals = num_locals - wasm_params;
    let l = Layout {
        slot_base: num_locals,
        pc: num_locals + max_stack,
        budget: num_locals + max_stack + 1,
    };
    let pc = l.pc;
    let budget = l.budget;
    let nblocks = an.block_starts.len() as u32;
    let mut block_of = vec![0u32; ops.len()];
    for (b, &start) in an.block_starts.iter().enumerate() {
        let end = an.block_starts.get(b + 1).copied().unwrap_or(ops.len());
        for entry in &mut block_of[start..end] {
            *entry = b as u32;
        }
    }

    let mut c = Code { bytes: Vec::new() };

    for i in 0..extra_locals {
        c.f64c(f64::NAN).set(wasm_params + i);
    }
    c.i32c(0).set(pc);
    c.i32c(super::loop_budget()).set(budget);

    c.op(0x03).op(0x40);
    for _ in 0..nblocks {
        c.op(0x02).op(0x40);
    }
    c.get(pc).op(0x0e).u32(nblocks);
    for b in 0..nblocks {
        c.u32(b);
    }
    c.u32(nblocks - 1);

    for (b, &start) in an.block_starts.iter().enumerate() {
        c.op(0x0b);
        let end = an.block_starts.get(b + 1).copied().unwrap_or(ops.len());
        let loop_depth = nblocks - 1 - b as u32;
        let jump = |c: &mut Code, target: usize, extra: u32| {
            let tb = block_of[target];
            c.i32c(tb as i32).set(pc);
            if tb <= b as u32 {
                c.get(budget).i32c(1).op(0x6b).op(0x22).u32(budget).op(0x45);
                c.op(0x04).op(0x40).op(0x00).op(0x0b);
            }
            c.op(0x0c).u32(loop_depth + extra);
        };
        for ip in start..end {
            progress.set(ip);
            let Some(st) = &an.entry[ip] else {
                continue;
            };
            let d = st.stack.len();
            let slot = |k: usize| l.slot(k);
            let op = &ops[ip];
            match op {
                Op::PushDouble { value } => {
                    c.f64c(*value).set(slot(d));
                }
                Op::PushInt { value } => {
                    c.f64c(*value as f64).set(slot(d));
                }
                Op::PushUint { value } => {
                    c.f64c(*value as f64).set(slot(d));
                }
                Op::PushTrue => {
                    c.f64c(1.0).set(slot(d));
                }
                Op::PushFalse => {
                    c.f64c(0.0).set(slot(d));
                }
                Op::Pop
                | Op::Nop
                | Op::Debug { .. }
                | Op::DebugLine { .. }
                | Op::DebugFile { .. }
                | Op::Coerce { .. }
                | Op::CoerceD => {}
                Op::Dup => {
                    c.get(slot(d - 1)).set(slot(d));
                }
                Op::Swap => {
                    c.get(slot(d - 1))
                        .get(slot(d - 2))
                        .set(slot(d - 1))
                        .set(slot(d - 2));
                }
                Op::GetLocal { index } => {
                    c.get(*index).set(slot(d));
                }
                Op::SetLocal { index } | Op::StoreLocal { index } => {
                    c.get(slot(d - 1)).set(*index);
                }
                Op::Kill { index } => {
                    c.f64c(f64::NAN).set(*index);
                }
                Op::IncLocal { index } | Op::DecLocal { index } => {
                    let o = if matches!(op, Op::IncLocal { .. }) {
                        0xa0
                    } else {
                        0xa1
                    };
                    c.get(*index).f64c(1.0).op(o).set(*index);
                }
                Op::IncLocalI { index } | Op::DecLocalI { index } => {
                    let o = if matches!(op, Op::IncLocalI { .. }) {
                        0x6a
                    } else {
                        0x6b
                    };
                    c.get(*index).toi32().i32c(1).op(o).op(0xb7).set(*index);
                }
                Op::Add { .. } | Op::Subtract { .. } | Op::Multiply | Op::Divide => {
                    let o = match op {
                        Op::Add { .. } => 0xa0,
                        Op::Subtract { .. } => 0xa1,
                        Op::Multiply => 0xa2,
                        _ => 0xa3,
                    };
                    c.get(slot(d - 2)).get(slot(d - 1)).op(o).set(slot(d - 2));
                }
                Op::AddI
                | Op::SubtractI
                | Op::MultiplyI
                | Op::BitAnd
                | Op::BitOr
                | Op::BitXor
                | Op::LShift
                | Op::RShift
                | Op::URShift => {
                    let (o, conv) = match op {
                        Op::AddI => (0x6a, 0xb7),
                        Op::SubtractI => (0x6b, 0xb7),
                        Op::MultiplyI => (0x6c, 0xb7),
                        Op::BitAnd => (0x71, 0xb7),
                        Op::BitOr => (0x72, 0xb7),
                        Op::BitXor => (0x73, 0xb7),
                        Op::LShift => (0x74, 0xb7),
                        Op::RShift => (0x75, 0xb7),
                        _ => (0x76, 0xb8),
                    };
                    c.get(slot(d - 2))
                        .toi32()
                        .get(slot(d - 1))
                        .toi32()
                        .op(o)
                        .op(conv)
                        .set(slot(d - 2));
                }
                Op::LessThan
                | Op::LessEquals
                | Op::GreaterThan
                | Op::GreaterEquals
                | Op::Equals
                | Op::StrictEquals => {
                    let o = match op {
                        Op::LessThan => 0x63,
                        Op::LessEquals => 0x65,
                        Op::GreaterThan => 0x64,
                        Op::GreaterEquals => 0x66,
                        _ => 0x61,
                    };
                    c.get(slot(d - 2))
                        .get(slot(d - 1))
                        .op(o)
                        .op(0xb8)
                        .set(slot(d - 2));
                }
                Op::Negate => {
                    c.get(slot(d - 1)).op(0x9a).set(slot(d - 1));
                }
                Op::NegateI => {
                    c.i32c(0)
                        .get(slot(d - 1))
                        .toi32()
                        .op(0x6b)
                        .op(0xb7)
                        .set(slot(d - 1));
                }
                Op::Increment | Op::Decrement => {
                    let o = if matches!(op, Op::Increment) {
                        0xa0
                    } else {
                        0xa1
                    };
                    c.get(slot(d - 1)).f64c(1.0).op(o).set(slot(d - 1));
                }
                Op::IncrementI | Op::DecrementI => {
                    let o = if matches!(op, Op::IncrementI) {
                        0x6a
                    } else {
                        0x6b
                    };
                    c.get(slot(d - 1))
                        .toi32()
                        .i32c(1)
                        .op(o)
                        .op(0xb7)
                        .set(slot(d - 1));
                }
                Op::Not => {
                    emit_truthy(&mut c, slot(d - 1), st.stack[d - 1])?;
                    c.op(0x45).op(0xb8).set(slot(d - 1));
                }
                Op::BitNot => {
                    c.get(slot(d - 1))
                        .toi32()
                        .i32c(-1)
                        .op(0x73)
                        .op(0xb7)
                        .set(slot(d - 1));
                }
                Op::CoerceI => {
                    c.get(slot(d - 1)).toi32().op(0xb7).set(slot(d - 1));
                }
                Op::CoerceU => {
                    c.get(slot(d - 1)).toi32().op(0xb8).set(slot(d - 1));
                }
                Op::CoerceDSwapPop => {
                    c.get(slot(d - 1)).set(slot(d - 2));
                }
                Op::CoerceISwapPop => {
                    c.get(slot(d - 1)).toi32().op(0xb7).set(slot(d - 2));
                }
                Op::CoerceUSwapPop => {
                    c.get(slot(d - 1)).toi32().op(0xb8).set(slot(d - 2));
                }
                Op::IfTrue { offset } | Op::IfFalse { offset } => {
                    emit_truthy(&mut c, slot(d - 1), st.stack[d - 1])?;
                    if matches!(op, Op::IfFalse { .. }) {
                        c.op(0x45);
                    }
                    c.op(0x04).op(0x40);
                    jump(&mut c, *offset, 1);
                    c.op(0x0b);
                }
                Op::Jump { offset } | Op::PopJump { offset } => {
                    jump(&mut c, *offset, 0);
                }
                Op::ReturnValue { .. } => {
                    c.get(slot(d - 1)).op(0x0f);
                }
                Op::ReturnVoid { .. } => {
                    c.f64c(0.0).op(0x0f);
                }
                _ => return None,
            }
        }
    }
    c.op(0x0b).op(0x00).op(0x0b);

    let mut body = Code { bytes: Vec::new() };
    let mut groups = 1u32;
    if extra_locals + max_stack > 0 {
        groups += 1;
    }
    body.u32(groups);
    if extra_locals + max_stack > 0 {
        body.u32(extra_locals + max_stack).op(F64);
    }
    body.u32(2).op(I32);
    body.bytes.extend_from_slice(&c.bytes);
    let main_body = body.bytes;

    let mut module = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let mut types = Code { bytes: Vec::new() };
    types.u32(2);
    types.op(0x60).u32(1).op(F64).u32(1).op(I32);
    types.op(0x60).u32(wasm_params);
    for _ in 0..wasm_params {
        types.op(F64);
    }
    types.u32(1).op(F64);
    section(&mut module, 1, &types.bytes);
    let mut imports = Code { bytes: Vec::new() };
    imports.u32(HELPERS.len() as u32);
    for (name, ty) in HELPERS {
        imports.name(IMPORT_MODULE).name(name).op(0x00).u32(ty);
    }
    section(&mut module, 2, &imports.bytes);
    section(&mut module, 3, &[2, 0, 1]);
    let mut exports = Code { bytes: Vec::new() };
    exports.u32(1).name(ENTRY_EXPORT).op(0x00).u32(F_TOI32 + 1);
    section(&mut module, 7, &exports.bytes);
    let helper = toi32_body();
    let mut code = Code { bytes: Vec::new() };
    code.u32(2);
    code.u32(helper.len() as u32);
    code.bytes.extend_from_slice(&helper);
    code.u32(main_body.len() as u32);
    code.bytes.extend_from_slice(&main_body);
    section(&mut module, 10, &code.bytes);
    Some(module)
}
