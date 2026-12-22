use super::analysis::{Analysis, SlotKind, St, Ty, natives};
use super::memory::{MemLayout, emit_inline_num_load, emit_inline_store};
use super::wasm::*;
use crate::avm2::object::TObject;
use crate::avm2::op::Op;
use gc_arena::Gc;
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

pub(super) fn emit_deopt(c: &mut Code, l: &Layout, ip: usize, st: &St<'_>) -> Option<()> {
    c.i32c(ip as i32).op(0x10).u32(F_DEOPT_BEGIN);
    for (i, t) in st.locals.iter().enumerate() {
        c.i32c(t.kind()? as i32)
            .get(i as u32)
            .op(0x10)
            .u32(F_DEOPT_VAL);
    }
    for (k, t) in st.stack.iter().enumerate() {
        c.i32c(t.kind()? as i32)
            .get(l.slot(k))
            .op(0x10)
            .u32(F_DEOPT_VAL);
    }
    c.f64c(0.0).op(0x0f);
    Some(())
}

pub(super) fn emit_null_check(
    c: &mut Code,
    l: &Layout,
    ip: usize,
    st: &St<'_>,
    local: u32,
    ty: Ty<'_>,
) -> Option<()> {
    match ty {
        Ty::Null => emit_deopt(c, l, ip, st),
        Ty::Const(_) => Some(()),
        Ty::Obj(_) => {
            c.get(local).f64c(0.0).op(0x63).op(0x04).op(0x40);
            emit_deopt(c, l, ip, st)?;
            c.op(0x0b);
            Some(())
        }
        _ => None,
    }
}

pub(super) fn emit_sentinel_check(
    c: &mut Code,
    l: &Layout,
    ip: usize,
    st: &St<'_>,
    local: u32,
) -> Option<()> {
    c.get(local).f64c(-1.5).op(0x63).op(0x04).op(0x40);
    emit_deopt(c, l, ip, st)?;
    c.op(0x0b);
    Some(())
}

pub(super) fn emit_truthy(c: &mut Code, local: u32, ty: Ty<'_>) -> Option<()> {
    if ty.objectish() {
        c.get(local).f64c(0.0).op(0x66);
    } else if ty.numeric() {
        c.truthy(local);
    } else {
        return None;
    }
    Some(())
}

pub(super) struct SlotLoad<'gc> {
    pub(super) kind: SlotKind<'gc>,
    pub(super) receiver: u32,
    pub(super) receiver_vn: u32,
    pub(super) receiver_ty: Ty<'gc>,
    pub(super) slot: u32,
    pub(super) out: u32,
}

#[expect(clippy::too_many_arguments)]
pub(super) fn emit_slot_load(
    c: &mut Code,
    vc: &mut Cache,
    l: &Layout,
    ip: usize,
    st: &St<'_>,
    mem: Option<&MemLayout>,
    addr: u32,
    temp_base: u32,
    load: SlotLoad<'_>,
) -> Option<u32> {
    if let Some((vn, t)) = vc.lookup(load.receiver_vn, load.slot) {
        c.get(temp_base + t).set(load.out);
        return Some(vn);
    }
    if !vc.checked.contains(&load.receiver_vn) {
        emit_null_check(c, l, ip, st, load.receiver, load.receiver_ty)?;
        vc.checked.push(load.receiver_vn);
    }
    let f = if matches!(load.kind, SlotKind::Obj(_)) {
        F_GET_OBJ
    } else {
        F_GET_NUM
    };
    let t = vc.temp();
    match mem {
        Some(m) if f == F_GET_NUM => {
            emit_inline_num_load(c, m, load.receiver, load.slot, addr);
            c.set(temp_base + t);
        }
        _ => {
            c.get(load.receiver)
                .i32c(load.slot as i32)
                .op(0x10)
                .u32(f)
                .set(temp_base + t);
        }
    }
    if f == F_GET_OBJ {
        emit_sentinel_check(c, l, ip, st, temp_base + t)?;
    }
    c.get(temp_base + t).set(load.out);
    let vn = vc.fresh();
    vc.loads.push((load.receiver_vn, load.slot, vn, t));
    Some(vn)
}

pub(super) struct Cache {
    next_vn: u32,
    locals: Vec<u32>,
    stack: Vec<u32>,
    loads: Vec<(u32, u32, u32, u32)>,
    checked: Vec<u32>,
    next_temp: u32,
    max_temp: u32,
}

impl Cache {
    fn fresh(&mut self) -> u32 {
        self.next_vn += 1;
        self.next_vn
    }
    fn reset(&mut self, num_locals: usize, depth: usize) {
        self.locals.clear();
        self.stack.clear();
        for _ in 0..num_locals {
            let v = self.fresh();
            self.locals.push(v);
        }
        for _ in 0..depth {
            let v = self.fresh();
            self.stack.push(v);
        }
        self.loads.clear();
        self.checked.clear();
        self.next_temp = 0;
    }
    fn temp(&mut self) -> u32 {
        let t = self.next_temp;
        self.next_temp += 1;
        self.max_temp = self.max_temp.max(self.next_temp);
        t
    }
    fn lookup(&self, recv: u32, slot: u32) -> Option<(u32, u32)> {
        self.loads
            .iter()
            .find(|e| e.0 == recv && e.1 == slot)
            .map(|e| (e.2, e.3))
    }
    fn pop(&mut self, n: usize) {
        for _ in 0..n {
            self.stack.pop();
        }
    }
    fn push_fresh(&mut self, n: usize) {
        for _ in 0..n {
            let v = self.fresh();
            self.stack.push(v);
        }
    }
}

pub(super) fn vn_effect(op: &Op<'_>) -> (usize, usize) {
    match op {
        Op::PushDouble { .. }
        | Op::PushInt { .. }
        | Op::PushUint { .. }
        | Op::PushTrue
        | Op::PushFalse
        | Op::PushNull => (0, 1),
        Op::Pop | Op::IfTrue { .. } | Op::IfFalse { .. } | Op::PopJump { .. } => (1, 0),
        Op::ReturnValue { .. } => (1, 0),
        Op::Add { .. }
        | Op::AddI
        | Op::Subtract { .. }
        | Op::SubtractI
        | Op::Multiply
        | Op::MultiplyI
        | Op::Divide
        | Op::BitAnd
        | Op::BitOr
        | Op::BitXor
        | Op::LShift
        | Op::RShift
        | Op::URShift
        | Op::LessThan
        | Op::LessEquals
        | Op::GreaterThan
        | Op::GreaterEquals
        | Op::Equals
        | Op::StrictEquals
        | Op::CoerceDSwapPop
        | Op::CoerceISwapPop
        | Op::CoerceUSwapPop => (2, 1),
        Op::Negate
        | Op::NegateI
        | Op::Increment
        | Op::IncrementI
        | Op::Decrement
        | Op::DecrementI
        | Op::BitNot
        | Op::Not
        | Op::CoerceI
        | Op::CoerceU => (1, 1),
        _ => (0, 0),
    }
}

pub(super) fn generate(
    ops: &[Op<'_>],
    an: &Analysis<'_>,
    num_params: u32,
    num_locals: u32,
    max_stack: u32,
    mem: Option<&MemLayout>,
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
    let addr = budget + 1;
    let temp_base = budget + 2;
    let nblocks = an.block_starts.len() as u32;
    let mut block_of = vec![0u32; ops.len()];
    for (b, &start) in an.block_starts.iter().enumerate() {
        let end = an.block_starts.get(b + 1).copied().unwrap_or(ops.len());
        for entry in &mut block_of[start..end] {
            *entry = b as u32;
        }
    }

    let mut c = Code { bytes: Vec::new() };
    let mut vc = Cache {
        next_vn: 0,
        locals: Vec::new(),
        stack: Vec::new(),
        loads: Vec::new(),
        checked: Vec::new(),
        next_temp: 0,
        max_temp: 0,
    };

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
        let jump =
            |c: &mut Code, target: usize, extra: u32, ip: usize, st: &St<'_>| -> Option<()> {
                let tb = block_of[target];
                c.i32c(tb as i32).set(pc);
                if tb <= b as u32 {
                    c.get(budget).i32c(1).op(0x6b).op(0x22).u32(budget).op(0x45);
                    c.op(0x04).op(0x40);
                    emit_deopt(c, &l, ip, st)?;
                    c.op(0x0b);
                }
                c.op(0x0c).u32(loop_depth + extra);
                Some(())
            };
        let mut in_sync = false;
        for ip in start..end {
            progress.set(ip);
            let Some(st) = &an.entry[ip] else {
                in_sync = false;
                continue;
            };
            let d = st.stack.len();
            if !in_sync || vc.stack.len() != d {
                vc.reset(num_locals as usize, d);
                in_sync = true;
            }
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
                Op::PushNull => {
                    c.f64c(-1.0).set(slot(d));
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
                    let v = *vc.stack.last()?;
                    vc.stack.push(v);
                    continue;
                }
                Op::Swap => {
                    c.get(slot(d - 1))
                        .get(slot(d - 2))
                        .set(slot(d - 1))
                        .set(slot(d - 2));
                    let n = vc.stack.len();
                    vc.stack.swap(n - 1, n - 2);
                    continue;
                }
                Op::GetLocal { index } => {
                    c.get(*index).set(slot(d));
                    let v = vc.locals[*index as usize];
                    vc.stack.push(v);
                    continue;
                }
                Op::SetLocal { index } | Op::StoreLocal { index } => {
                    c.get(slot(d - 1)).set(*index);
                    let v = *vc.stack.last()?;
                    vc.locals[*index as usize] = v;
                    if matches!(op, Op::SetLocal { .. }) {
                        vc.stack.pop();
                    }
                    continue;
                }
                Op::Kill { index } => {
                    c.f64c(f64::NAN).set(*index);
                    vc.locals[*index as usize] = vc.fresh();
                    continue;
                }
                Op::GetLocalSlot { local, slot: s } => {
                    let load = SlotLoad {
                        kind: an.slots[ip]?,
                        receiver: *local,
                        receiver_vn: vc.locals[*local as usize],
                        receiver_ty: st.locals[*local as usize],
                        slot: *s,
                        out: slot(d),
                    };
                    let vn =
                        emit_slot_load(&mut c, &mut vc, &l, ip, st, mem, addr, temp_base, load)?;
                    vc.stack.push(vn);
                    continue;
                }
                Op::GetSlot { index } => {
                    let k = an.slots[ip]?;
                    let recv_vn = vc.stack.pop()?;
                    let load = SlotLoad {
                        kind: k,
                        receiver: slot(d - 1),
                        receiver_vn: recv_vn,
                        receiver_ty: st.stack[d - 1],
                        slot: *index as u32,
                        out: slot(d - 1),
                    };
                    let vn =
                        emit_slot_load(&mut c, &mut vc, &l, ip, st, mem, addr, temp_base, load)?;
                    vc.stack.push(vn);
                    continue;
                }
                Op::SetSlot { index }
                | Op::SetSlotNoCoerce { index }
                | Op::SetSlotCoerceI { index } => {
                    let k = an.slots[ip]?;
                    let recv_vn = vc.stack[d - 2];
                    if !vc.checked.contains(&recv_vn) {
                        emit_null_check(&mut c, &l, ip, st, slot(d - 2), st.stack[d - 2])?;
                        vc.checked.push(recv_vn);
                    }
                    let vt = st.stack[d - 1];
                    if let Some(m) = mem
                        && matches!(k, SlotKind::Number | SlotKind::Int)
                    {
                        emit_inline_store(
                            &mut c,
                            m,
                            slot(d - 2),
                            slot(d - 1),
                            *index as u32,
                            addr,
                            k == SlotKind::Int,
                        );
                        let s = *index as u32;
                        vc.loads.retain(|e| e.1 != s);
                        vc.pop(2);
                        continue;
                    }
                    c.get(slot(d - 2)).i32c(*index as i32);
                    let kind = match k {
                        SlotKind::Number => {
                            c.get(slot(d - 1));
                            0
                        }
                        SlotKind::Int => {
                            c.get(slot(d - 1)).toi32().op(0xb7);
                            1
                        }
                        SlotKind::Obj(_) => {
                            c.get(slot(d - 1));
                            2
                        }
                        SlotKind::Bool => {
                            if vt == Ty::Bool {
                                c.get(slot(d - 1));
                            } else {
                                c.truthy(slot(d - 1)).op(0xb8);
                            }
                            3
                        }
                        SlotKind::Uint => {
                            c.get(slot(d - 1)).toi32().op(0xb8);
                            4
                        }
                    };
                    c.i32c(kind).op(0x10).u32(F_SET);
                    let s = *index as u32;
                    vc.loads.retain(|e| e.1 != s);
                    vc.pop(2);
                    continue;
                }
                Op::CallMethod {
                    index,
                    num_args,
                    push_return_value,
                } => {
                    let code = an.calls[ip]?;
                    let n = *num_args as usize;
                    let recv = d - 1 - n;
                    let recv_vn = vc.stack[recv];
                    if !vc.checked.contains(&recv_vn) {
                        emit_null_check(&mut c, &l, ip, st, slot(recv), st.stack[recv])?;
                        vc.checked.push(recv_vn);
                    }
                    for k in 0..n {
                        let t = st.stack[recv + 1 + k];
                        c.i32c(t.kind()? as i32)
                            .get(slot(recv + 1 + k))
                            .op(0x10)
                            .u32(F_ARG);
                    }
                    c.get(slot(recv))
                        .i32c(*index as i32)
                        .i32c(code as i32)
                        .op(0x10)
                        .u32(F_CALL);
                    if *push_return_value {
                        c.set(slot(recv));
                    } else {
                        c.op(0x1a);
                    }
                    c.op(0x10).u32(F_STATUS).op(0x04).op(0x40);
                    c.f64c(0.0).op(0x0f);
                    c.op(0x0b);
                    vc.loads.clear();
                    vc.pop(n + 1);
                    if *push_return_value {
                        vc.push_fresh(1);
                    }
                    continue;
                }
                Op::GetScriptGlobals { .. } => {
                    let i = an.calls[ip]?;
                    let base = Gc::as_ptr(an.consts.get(i as usize)?.gc_base()) as usize as f64;
                    c.f64c(base).set(slot(d));
                }
                Op::CallNative {
                    num_args,
                    push_return_value,
                    ..
                } => {
                    let id = an.calls[ip]?;
                    let n = *num_args as usize;
                    let recv = d - 1 - n;
                    let inline = natives().get(id as usize)?.1;
                    if inline != 0 && n == 1 {
                        c.get(slot(recv + 1)).op(inline);
                    } else {
                        for k in 0..n {
                            let t = st.stack[recv + 1 + k];
                            c.i32c(t.kind()? as i32)
                                .get(slot(recv + 1 + k))
                                .op(0x10)
                                .u32(F_ARG);
                        }
                        c.i32c(id as i32).op(0x10).u32(F_NATIVE);
                    }
                    if *push_return_value {
                        c.set(slot(recv));
                    } else {
                        c.op(0x1a);
                    }
                    vc.pop(n + 1);
                    if *push_return_value {
                        vc.push_fresh(1);
                    }
                    continue;
                }
                Op::IncLocal { index } | Op::DecLocal { index } => {
                    let o = if matches!(op, Op::IncLocal { .. }) {
                        0xa0
                    } else {
                        0xa1
                    };
                    c.get(*index).f64c(1.0).op(o).set(*index);
                    vc.locals[*index as usize] = vc.fresh();
                    continue;
                }
                Op::IncLocalI { index } | Op::DecLocalI { index } => {
                    let o = if matches!(op, Op::IncLocalI { .. }) {
                        0x6a
                    } else {
                        0x6b
                    };
                    c.get(*index).toi32().i32c(1).op(o).op(0xb7).set(*index);
                    vc.locals[*index as usize] = vc.fresh();
                    continue;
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
                    jump(&mut c, *offset, 1, ip, st)?;
                    c.op(0x0b);
                }
                Op::Jump { offset } | Op::PopJump { offset } => {
                    jump(&mut c, *offset, 0, ip, st)?;
                }
                Op::ReturnValue { .. } => {
                    c.get(slot(d - 1)).op(0x0f);
                }
                Op::ReturnVoid { .. } => {
                    c.f64c(0.0).op(0x0f);
                }
                _ => return None,
            }
            let (pops, pushes) = vn_effect(op);
            vc.pop(pops);
            vc.push_fresh(pushes);
        }
    }
    c.op(0x0b).op(0x00).op(0x0b);

    let mut body = Code { bytes: Vec::new() };
    let mut groups = 1u32;
    if extra_locals + max_stack > 0 {
        groups += 1;
    }
    if vc.max_temp > 0 {
        groups += 1;
    }
    body.u32(groups);
    if extra_locals + max_stack > 0 {
        body.u32(extra_locals + max_stack).op(F64);
    }
    body.u32(3).op(I32);
    if vc.max_temp > 0 {
        body.u32(vc.max_temp).op(F64);
    }
    body.bytes.extend_from_slice(&c.bytes);
    let main_body = body.bytes;

    let mut module = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let mut types = Code { bytes: Vec::new() };
    types.u32(9);
    types.op(0x60).u32(1).op(F64).u32(1).op(I32);
    types.op(0x60).u32(wasm_params);
    for _ in 0..wasm_params {
        types.op(F64);
    }
    types.u32(1).op(F64);
    types.op(0x60).u32(2).op(F64).op(I32).u32(1).op(F64);
    types.op(0x60).u32(4).op(F64).op(I32).op(F64).op(I32).u32(0);
    types.op(0x60).u32(1).op(I32).u32(0);
    types.op(0x60).u32(2).op(I32).op(F64).u32(0);
    types.op(0x60).u32(3).op(F64).op(I32).op(I32).u32(1).op(F64);
    types.op(0x60).u32(0).u32(1).op(I32);
    types.op(0x60).u32(1).op(I32).u32(1).op(F64);
    section(&mut module, 1, &types.bytes);
    let mut imports = Code { bytes: Vec::new() };
    imports.u32(HELPERS.len() as u32 + mem.is_some() as u32);
    for (name, ty) in HELPERS {
        imports.name(IMPORT_MODULE).name(name).op(0x00).u32(ty);
    }
    if mem.is_some() {
        imports
            .name(IMPORT_MODULE)
            .name(MEMORY_IMPORT)
            .op(0x02)
            .op(0x00)
            .u32(0);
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
