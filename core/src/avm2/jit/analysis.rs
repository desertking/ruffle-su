use super::{NumKind, is_object_class, num_kind};
use crate::avm2::activation::Activation;
use crate::avm2::class::Class;
use crate::avm2::object::{Object, TObject};
use crate::avm2::op::Op;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RetKind {
    Void,
    Num,
    Bool,
    Obj,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ty<'gc> {
    Num,
    Bool,
    Obj(Class<'gc>),
    Const(u16),
    Null,
    Undef,
    Mixed,
}

impl Ty<'_> {
    pub(super) fn numeric(self) -> bool {
        matches!(self, Ty::Num | Ty::Bool)
    }
    pub(super) fn objectish(self) -> bool {
        matches!(self, Ty::Obj(_) | Ty::Null | Ty::Const(_))
    }
    pub(super) fn kind(self) -> Option<u32> {
        match self {
            Ty::Num => Some(0),
            Ty::Bool => Some(1),
            Ty::Obj(_) | Ty::Null | Ty::Const(_) => Some(2),
            Ty::Undef => Some(3),
            Ty::Mixed => None,
        }
    }
}

pub(super) fn join<'gc>(a: Ty<'gc>, b: Ty<'gc>) -> Ty<'gc> {
    match (a, b) {
        _ if a == b => a,
        (Ty::Obj(c), Ty::Null) | (Ty::Null, Ty::Obj(c)) => Ty::Obj(c),
        _ => Ty::Mixed,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SlotKind<'gc> {
    Number,
    Int,
    Uint,
    Bool,
    Obj(Class<'gc>),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct St<'gc> {
    pub(super) locals: Vec<Ty<'gc>>,
    pub(super) stack: Vec<Ty<'gc>>,
}

pub(super) struct Analysis<'gc> {
    pub(super) entry: Vec<Option<St<'gc>>>,
    pub(super) slots: Vec<Option<SlotKind<'gc>>>,
    pub(super) calls: Vec<Option<u32>>,
    pub(super) consts: Vec<Object<'gc>>,
    pub(super) block_starts: Vec<usize>,
    pub(super) ret: Option<RetKind>,
}

pub(super) fn slot_kind<'gc>(
    activation: &mut Activation<'_, 'gc>,
    consts: &[Object<'gc>],
    receiver: Ty<'gc>,
    slot: usize,
) -> Option<SlotKind<'gc>> {
    let vtable = match receiver {
        Ty::Obj(class) => class.vtable(),
        Ty::Const(i) => consts.get(i as usize)?.vtable(),
        _ => return None,
    };
    let mut pc = vtable.slot_class(slot)?;
    let slot_class = pc.get_class(activation).ok()??;
    match num_kind(activation, Some(slot_class)) {
        Some(NumKind::Number) => return Some(SlotKind::Number),
        Some(NumKind::Int) => return Some(SlotKind::Int),
        Some(NumKind::Uint) => return Some(SlotKind::Uint),
        None => {}
    }
    if slot_class == activation.avm2().class_defs().boolean {
        return Some(SlotKind::Bool);
    }
    if is_object_class(activation, slot_class) {
        Some(SlotKind::Obj(slot_class))
    } else {
        None
    }
}

pub(super) type Native = crate::avm2::method::NativeMethodImpl;

pub(super) fn natives() -> [(Native, u8); 18] {
    use crate::avm2::globals::math;
    [
        (math::abs, 0x99),
        (math::ceil, 0x9b),
        (math::floor, 0x9c),
        (math::sqrt, 0x9f),
        (math::acos, 0),
        (math::asin, 0),
        (math::atan, 0),
        (math::cos, 0),
        (math::exp, 0),
        (math::log, 0),
        (math::sin, 0),
        (math::tan, 0),
        (math::round, 0),
        (math::atan2, 0),
        (math::max, 0),
        (math::min, 0),
        (math::pow, 0),
        (math::random, 0),
    ]
}

pub(super) fn native_id(method: Native) -> Option<u32> {
    natives()
        .iter()
        .position(|(f, _)| std::ptr::fn_addr_eq(*f, method))
        .map(|i| i as u32)
}

pub(super) fn identity_comparable<'gc>(activation: &mut Activation<'_, 'gc>, t: Ty<'gc>) -> bool {
    let Ty::Obj(c) = t else {
        return t == Ty::Null;
    };
    let qname = activation.avm2().classes().qname.inner_class_definition();
    let defs = activation.avm2().class_defs();
    !(c.has_class_in_chain(defs.xml)
        || c.has_class_in_chain(defs.xml_list)
        || c.has_class_in_chain(qname)
        || c.has_class_in_chain(defs.namespace))
}

pub(super) fn read_ty(kind: SlotKind<'_>) -> Ty<'_> {
    match kind {
        SlotKind::Number | SlotKind::Int | SlotKind::Uint => Ty::Num,
        SlotKind::Bool => Ty::Bool,
        SlotKind::Obj(c) => Ty::Obj(c),
    }
}

pub(super) fn can_write<'gc>(kind: SlotKind<'gc>, value: Ty<'gc>) -> bool {
    match kind {
        SlotKind::Number | SlotKind::Int | SlotKind::Bool | SlotKind::Uint => value.numeric(),
        SlotKind::Obj(c) => match value {
            Ty::Null => true,
            Ty::Obj(v) => v.has_class_in_chain(c),
            _ => false,
        },
    }
}

pub(super) fn liveness(ops: &[Op<'_>], num_locals: usize) -> Vec<Vec<bool>> {
    let n = ops.len();
    let mut live = vec![vec![false; num_locals]; n + 1];
    let mut changed = true;
    while changed {
        changed = false;
        for ip in (0..n).rev() {
            let mut out = vec![false; num_locals];
            let add = |t: usize, out: &mut Vec<bool>| {
                if t <= n {
                    for (o, l) in out.iter_mut().zip(live[t].iter()) {
                        *o |= *l;
                    }
                }
            };
            match &ops[ip] {
                Op::IfTrue { offset } | Op::IfFalse { offset } => {
                    add(*offset, &mut out);
                    add(ip + 1, &mut out);
                }
                Op::Jump { offset } | Op::PopJump { offset } => add(*offset, &mut out),
                Op::ReturnValue { .. } | Op::ReturnVoid { .. } => {}
                _ => add(ip + 1, &mut out),
            }
            match &ops[ip] {
                Op::SetLocal { index } | Op::StoreLocal { index } | Op::Kill { index } => {
                    if let Some(l) = out.get_mut(*index as usize) {
                        *l = false;
                    }
                }
                Op::GetLocalSlot { local: index, .. }
                | Op::GetLocal { index }
                | Op::IncLocal { index }
                | Op::IncLocalI { index }
                | Op::DecLocal { index }
                | Op::DecLocalI { index } => {
                    if let Some(l) = out.get_mut(*index as usize) {
                        *l = true;
                    }
                }
                _ => {}
            }
            if out != live[ip] {
                live[ip] = out;
                changed = true;
            }
        }
    }
    live
}

pub(super) fn analyze<'gc>(
    activation: &mut Activation<'_, 'gc>,
    ops: &[Op<'gc>],
    init: Vec<Ty<'gc>>,
) -> Result<Analysis<'gc>, String> {
    let n = ops.len();
    let num_locals = init.len();
    let mut entry: Vec<Option<St<'gc>>> = vec![None; n];
    let mut slots: Vec<Option<SlotKind<'gc>>> = vec![None; n];
    let mut calls: Vec<Option<u32>> = vec![None; n];
    let mut consts: Vec<Object<'gc>> = Vec::new();
    let mut leaders = vec![false; n + 1];
    let mut ret: Option<RetKind> = None;
    leaders[0] = true;
    let mut work = vec![0usize];
    entry[0] = Some(St {
        locals: init,
        stack: Vec::new(),
    });

    let fail = |ip: usize, op: &Op<'gc>, why: &str| {
        let next: Vec<String> = ops[ip + 1..(ip + 4).min(n)]
            .iter()
            .map(|o| format!("{o:?}").chars().take(60).collect())
            .collect();
        format!("ip {ip} {op:?}: {why} / next {next:?}")
    };

    while let Some(ip) = work.pop() {
        let mut st = entry[ip].clone().ok_or("no state")?;
        let op = &ops[ip];
        let mut succ: Vec<usize> = Vec::new();
        let mut falls = true;
        macro_rules! pop {
            () => {
                st.stack.pop().ok_or_else(|| fail(ip, op, "underflow"))?
            };
        }
        macro_rules! need {
            ($c:expr, $why:expr) => {
                if !$c {
                    return Err(fail(ip, op, $why));
                }
            };
        }
        let local_ok = |index: u32| (index as usize) < num_locals;
        match op {
            Op::PushDouble { .. } | Op::PushInt { .. } | Op::PushUint { .. } => {
                st.stack.push(Ty::Num)
            }
            Op::PushTrue | Op::PushFalse => st.stack.push(Ty::Bool),
            Op::PushNull => st.stack.push(Ty::Null),
            Op::GetLocal { index } => {
                need!(local_ok(*index), "local");
                st.stack.push(st.locals[*index as usize]);
            }
            Op::SetLocal { index } | Op::StoreLocal { index } => {
                need!(local_ok(*index), "local");
                let t = if matches!(op, Op::SetLocal { .. }) {
                    pop!()
                } else {
                    *st.stack.last().ok_or("underflow")?
                };
                st.locals[*index as usize] = t;
            }
            Op::Kill { index } => {
                need!(local_ok(*index), "local");
                st.locals[*index as usize] = Ty::Undef;
            }
            Op::IncLocal { index }
            | Op::IncLocalI { index }
            | Op::DecLocal { index }
            | Op::DecLocalI { index } => {
                need!(local_ok(*index), "local");
                let t = st.locals[*index as usize];
                need!(t.numeric() || t == Ty::Undef, "inc type");
                st.locals[*index as usize] = Ty::Num;
            }
            Op::GetLocalSlot { local, slot } => {
                need!(local_ok(*local), "local");
                let r = st.locals[*local as usize];
                let k = slot_kind(activation, &consts, r, *slot as usize)
                    .ok_or_else(|| fail(ip, op, "slot type"))?;
                slots[ip] = Some(k);
                st.stack.push(read_ty(k));
            }
            Op::GetSlot { index } => {
                let r = pop!();
                let k = slot_kind(activation, &consts, r, *index)
                    .ok_or_else(|| fail(ip, op, "slot type"))?;
                slots[ip] = Some(k);
                st.stack.push(read_ty(k));
            }
            Op::SetSlot { index }
            | Op::SetSlotNoCoerce { index }
            | Op::SetSlotCoerceI { index } => {
                let v = pop!();
                let r = pop!();
                let mut k = slot_kind(activation, &consts, r, *index)
                    .ok_or_else(|| fail(ip, op, "slot type"))?;
                if matches!(op, Op::SetSlotCoerceI { .. }) {
                    k = SlotKind::Int;
                }
                if !can_write(k, v) {
                    return Err(fail(ip, op, &format!("slot write type {v:?}")));
                }
                slots[ip] = Some(k);
            }
            Op::CallMethod {
                index,
                num_args,
                push_return_value,
            } => {
                let mut arg_tys = Vec::new();
                for _ in 0..*num_args {
                    let t = pop!();
                    need!(t.kind().is_some(), "arg type");
                    arg_tys.push(t);
                }
                let r = pop!();
                let Ty::Obj(class) = r else {
                    return Err(fail(ip, op, "call receiver"));
                };
                let callee = class
                    .vtable()
                    .get_method(*index)
                    .ok_or_else(|| fail(ip, op, "no method"))?;
                callee
                    .resolve_info(activation)
                    .map_err(|_| fail(ip, op, "resolve"))?;
                let (ret_ty, code) = match callee.resolved_return_type() {
                    Some(c) if c.is_builtin_void() => (Ty::Undef, 3),
                    Some(c) => match num_kind(activation, Some(c)) {
                        Some(_) => (Ty::Num, 0),
                        None if c == activation.avm2().class_defs().boolean => (Ty::Bool, 1),
                        None if is_object_class(activation, c) => (Ty::Obj(c), 2),
                        None => {
                            if *push_return_value {
                                return Err(fail(ip, op, "return class"));
                            }
                            (Ty::Undef, 3)
                        }
                    },
                    None => {
                        if *push_return_value {
                            return Err(fail(ip, op, "untyped return"));
                        }
                        (Ty::Undef, 3)
                    }
                };
                calls[ip] = Some(code);
                if *push_return_value {
                    st.stack.push(ret_ty);
                }
            }
            Op::GetScriptGlobals { script } => {
                let globals = script
                    .globals_if_initialized()
                    .ok_or_else(|| fail(ip, op, "globals not initialized"))?;
                let index = match consts.iter().position(|c| Object::ptr_eq(*c, globals)) {
                    Some(i) => i,
                    None => {
                        consts.push(globals);
                        consts.len() - 1
                    }
                };
                calls[ip] = Some(index as u32);
                st.stack.push(Ty::Const(index as u16));
            }
            Op::CallNative {
                method,
                num_args,
                push_return_value,
            } => {
                let id = native_id(*method).ok_or_else(|| fail(ip, op, "unknown native"))?;
                for _ in 0..*num_args {
                    let t = pop!();
                    need!(t.numeric(), "native arg");
                }
                let r = pop!();
                need!(r.kind().is_some(), "native receiver");
                calls[ip] = Some(id);
                if *push_return_value {
                    st.stack.push(Ty::Num);
                }
            }
            Op::Pop => {
                pop!();
            }
            Op::Dup => {
                let t = *st.stack.last().ok_or("underflow")?;
                st.stack.push(t);
            }
            Op::Swap => {
                let len = st.stack.len();
                need!(len >= 2, "underflow");
                st.stack.swap(len - 1, len - 2);
            }
            Op::Nop | Op::Debug { .. } | Op::DebugLine { .. } | Op::DebugFile { .. } => {}
            Op::Coerce { class } => {
                let t = pop!();
                let ok = match t {
                    Ty::Null => is_object_class(activation, *class),
                    Ty::Obj(c) => c.has_class_in_chain(*class),
                    _ => false,
                };
                need!(ok, "coerce");
                st.stack.push(t);
            }
            Op::Equals | Op::StrictEquals => {
                let b = pop!();
                let a = pop!();
                let objects_ok = a.objectish()
                    && b.objectish()
                    && identity_comparable(activation, a)
                    && identity_comparable(activation, b);
                need!((a == Ty::Num && b == Ty::Num) || objects_ok, "equals type");
                st.stack.push(Ty::Bool);
            }
            Op::LessThan | Op::LessEquals | Op::GreaterThan | Op::GreaterEquals => {
                let b = pop!();
                let a = pop!();
                need!(a.numeric() && b.numeric(), "compare type");
                st.stack.push(Ty::Bool);
            }
            Op::Not => {
                let t = pop!();
                need!(t.numeric() || t.objectish(), "not type");
                st.stack.push(Ty::Bool);
            }
            Op::IfTrue { offset } | Op::IfFalse { offset } => {
                let t = pop!();
                need!(t.numeric() || t.objectish(), "branch type");
                succ.push(*offset);
            }
            Op::Jump { offset } => {
                succ.push(*offset);
                falls = false;
            }
            Op::PopJump { offset } => {
                pop!();
                succ.push(*offset);
                falls = false;
            }
            Op::ReturnValue { .. } => {
                let t = pop!();
                let k = match t {
                    Ty::Num => RetKind::Num,
                    Ty::Bool => RetKind::Bool,
                    Ty::Obj(_) | Ty::Null => RetKind::Obj,
                    _ => return Err(fail(ip, op, "return type")),
                };
                need!(ret.is_none() || ret == Some(k), "return kinds");
                ret = Some(k);
                falls = false;
            }
            Op::ReturnVoid { return_type } => {
                need!(
                    return_type.is_none_or(|c| c.is_builtin_void()),
                    "return void type"
                );
                need!(ret.is_none() || ret == Some(RetKind::Void), "return kinds");
                ret = Some(RetKind::Void);
                falls = false;
            }
            Op::CoerceD | Op::CoerceI | Op::CoerceU => {
                let t = pop!();
                need!(t.numeric(), "coerce num");
                st.stack.push(Ty::Num);
            }
            Op::CoerceDSwapPop | Op::CoerceISwapPop | Op::CoerceUSwapPop => {
                let t = pop!();
                pop!();
                need!(t.numeric(), "coerce num");
                st.stack.push(Ty::Num);
            }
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
            | Op::URShift => {
                let b = pop!();
                let a = pop!();
                need!(a.numeric() && b.numeric(), "arith type");
                st.stack.push(Ty::Num);
            }
            Op::Negate
            | Op::NegateI
            | Op::Increment
            | Op::IncrementI
            | Op::Decrement
            | Op::DecrementI
            | Op::BitNot => {
                let t = pop!();
                need!(t.numeric(), "unary type");
                st.stack.push(Ty::Num);
            }
            _ => return Err(fail(ip, op, "unsupported")),
        }
        if !succ.is_empty() || !falls {
            leaders[ip + 1] = true;
        }
        for &t in &succ {
            need!(t < n, "target");
            leaders[t] = true;
        }
        if falls {
            need!(ip + 1 < n, "fallthrough");
            succ.push(ip + 1);
        }
        for t in succ {
            match &mut entry[t] {
                Some(existing) => {
                    need!(existing.stack.len() == st.stack.len(), "stack depth");
                    let mut changed = false;
                    for (e, s) in existing
                        .stack
                        .iter_mut()
                        .chain(existing.locals.iter_mut())
                        .zip(st.stack.iter().chain(st.locals.iter()))
                    {
                        let j = join(*e, *s);
                        if j != *e {
                            *e = j;
                            changed = true;
                        }
                    }
                    if changed {
                        work.push(t);
                    }
                }
                slot @ None => {
                    *slot = Some(st.clone());
                    work.push(t);
                }
            }
        }
    }

    let live = liveness(ops, num_locals);
    for (ip, state) in entry.iter_mut().enumerate() {
        if let Some(state) = state {
            for (i, t) in state.locals.iter_mut().enumerate() {
                if *t == Ty::Mixed && !live[ip][i] {
                    *t = Ty::Undef;
                }
            }
        }
    }

    let block_starts: Vec<usize> = (0..n).filter(|&i| leaders[i]).collect();
    Ok(Analysis {
        entry,
        slots,
        calls,
        consts,
        block_starts,
        ret,
    })
}
