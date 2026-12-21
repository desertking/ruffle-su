use crate::avm2::activation::Activation;
use crate::avm2::error::Error;
use crate::avm2::function::FunctionArgs;
use crate::avm2::method::Method;
use crate::avm2::op::Op;
use crate::avm2::value::Value;
use std::cell::{Cell, RefCell};
use swf::avm2::types::MethodFlags as AbcMethodFlags;

pub trait JitBackend {
    fn instantiate(&self, wasm: &[u8]) -> Option<u32>;
    fn call(&self, handle: u32, args: &[f64]) -> Option<f64>;
}

thread_local! {
    static BACKEND: RefCell<Option<Box<dyn JitBackend>>> = const { RefCell::new(None) };
    static STATS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}

pub fn set_jit_backend(backend: Option<Box<dyn JitBackend>>) {
    BACKEND.with(|b| *b.borrow_mut() = backend);
}

pub fn jit_stats() -> (u32, u32) {
    STATS.with(|s| s.get())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JitState {
    Counting(u16),
    Failed,
    Compiled(u32),
}

const THRESHOLD: u16 = 32;
const LOOP_BUDGET: i32 = 200_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumKind {
    Number,
    Int,
    Uint,
}

fn num_kind<'gc>(
    activation: &mut Activation<'_, 'gc>,
    class: Option<crate::avm2::class::Class<'gc>>,
) -> Option<NumKind> {
    let defs = activation.avm2().class_defs();
    let class = class?;
    if class == defs.number {
        Some(NumKind::Number)
    } else if class == defs.int {
        Some(NumKind::Int)
    } else if class == defs.uint {
        Some(NumKind::Uint)
    } else {
        None
    }
}

pub fn try_exec<'gc>(
    method: Method<'gc>,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Result<Option<Value<'gc>>, Error<'gc>> {
    let handle = match method.jit_state() {
        JitState::Failed => return Ok(None),
        JitState::Counting(n) => {
            if n < THRESHOLD {
                method.set_jit_state(JitState::Counting(n + 1));
                return Ok(None);
            }
            let has_backend = BACKEND.with(|b| b.borrow().is_some());
            let compiled = if has_backend {
                compile(method, activation)
            } else {
                None
            };
            match compiled {
                Some(handle) => {
                    method.set_jit_state(JitState::Compiled(handle));
                    STATS.with(|s| {
                        let (ok, failed) = s.get();
                        s.set((ok + 1, failed));
                    });
                    handle
                }
                None => {
                    method.set_jit_state(JitState::Failed);
                    STATS.with(|s| {
                        let (ok, failed) = s.get();
                        s.set((ok, failed + 1));
                    });
                    return Ok(None);
                }
            }
        }
        JitState::Compiled(handle) => handle,
    };

    let params = method.resolved_param_config();
    if arguments.len() != params.len() || params.len() > 8 {
        return Ok(None);
    }
    let mut args = [0.0f64; 8];
    for (i, (arg, param)) in arguments.iter().zip(params.iter()).enumerate() {
        let raw = match arg {
            Value::Number(n) => n,
            Value::Integer(n) => n as f64,
            _ => return Ok(None),
        };
        args[i] = match num_kind(activation, param.param_type) {
            Some(NumKind::Number) => raw,
            Some(NumKind::Int) => to_i32(raw) as f64,
            Some(NumKind::Uint) => to_i32(raw) as u32 as f64,
            None => return Ok(None),
        };
    }

    let result = BACKEND.with(|b| {
        b.borrow()
            .as_ref()
            .and_then(|backend| backend.call(handle, &args[..params.len()]))
    });
    let Some(result) = result else {
        method.set_jit_state(JitState::Failed);
        return Ok(None);
    };

    let value = Value::Number(result);
    match method.resolved_return_type() {
        Some(class) => Ok(Some(value.coerce_to_type(activation, class)?)),
        None => Ok(None),
    }
}

fn to_i32(n: f64) -> i32 {
    if !n.is_finite() {
        return 0;
    }
    let t = n.trunc();
    let m = t - (t / 4294967296.0).floor() * 4294967296.0;
    m as i64 as u32 as i32
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ty {
    Num,
    Bool,
    Mixed,
}

fn join(a: Ty, b: Ty) -> Ty {
    if a == b { a } else { Ty::Mixed }
}

struct Analysis {
    entry: Vec<Option<Vec<Ty>>>,
    block_starts: Vec<usize>,
}

fn effect(op: &Op<'_>) -> Option<(usize, usize)> {
    Some(match op {
        Op::PushDouble { .. }
        | Op::PushInt { .. }
        | Op::PushUint { .. }
        | Op::PushTrue
        | Op::PushFalse
        | Op::GetLocal { .. } => (0, 1),
        Op::Pop
        | Op::SetLocal { .. }
        | Op::IfTrue { .. }
        | Op::IfFalse { .. }
        | Op::PopJump { .. } => (1, 0),
        Op::Dup => (1, 2),
        Op::Swap => (2, 2),
        Op::StoreLocal { .. } => (1, 1),
        Op::Kill { .. }
        | Op::Nop
        | Op::Debug { .. }
        | Op::DebugLine { .. }
        | Op::DebugFile { .. }
        | Op::IncLocal { .. }
        | Op::IncLocalI { .. }
        | Op::DecLocal { .. }
        | Op::DecLocalI { .. }
        | Op::Jump { .. } => (0, 0),
        Op::Add { .. }
        | Op::AddI
        | Op::Subtract { .. }
        | Op::SubtractI
        | Op::Multiply
        | Op::MultiplyI
        | Op::Divide
        | Op::LessThan
        | Op::LessEquals
        | Op::GreaterThan
        | Op::GreaterEquals
        | Op::Equals
        | Op::StrictEquals
        | Op::BitAnd
        | Op::BitOr
        | Op::BitXor
        | Op::LShift
        | Op::RShift
        | Op::URShift
        | Op::CoerceDSwapPop
        | Op::CoerceISwapPop
        | Op::CoerceUSwapPop => (2, 1),
        Op::Negate
        | Op::NegateI
        | Op::Increment
        | Op::IncrementI
        | Op::Decrement
        | Op::DecrementI
        | Op::Not
        | Op::BitNot
        | Op::CoerceD
        | Op::CoerceI
        | Op::CoerceU => (1, 1),
        Op::ReturnValue { .. } => (1, 0),
        _ => return None,
    })
}

fn analyze(ops: &[Op<'_>], num_locals: usize) -> Option<Analysis> {
    let n = ops.len();
    let mut entry: Vec<Option<Vec<Ty>>> = vec![None; n];
    let mut leaders = vec![false; n + 1];
    leaders[0] = true;
    let mut work = vec![0usize];
    entry[0] = Some(Vec::new());

    while let Some(ip) = work.pop() {
        let mut stack = entry[ip].clone()?;
        let op = &ops[ip];
        let (pops, _) = effect(op)?;
        if stack.len() < pops {
            return None;
        }
        let local_ok = |index: u32| index >= 1 && (index as usize) < num_locals;
        let mut succ: Vec<usize> = Vec::new();
        let mut falls = true;
        match op {
            Op::PushDouble { .. } | Op::PushInt { .. } | Op::PushUint { .. } => stack.push(Ty::Num),
            Op::PushTrue | Op::PushFalse => stack.push(Ty::Bool),
            Op::GetLocal { index } => {
                if !local_ok(*index) {
                    return None;
                }
                stack.push(Ty::Num);
            }
            Op::SetLocal { index } | Op::StoreLocal { index } => {
                if !local_ok(*index) || *stack.last()? != Ty::Num {
                    return None;
                }
                if matches!(op, Op::SetLocal { .. }) {
                    stack.pop();
                }
            }
            Op::Kill { index }
            | Op::IncLocal { index }
            | Op::IncLocalI { index }
            | Op::DecLocal { index }
            | Op::DecLocalI { index } => {
                if !local_ok(*index) {
                    return None;
                }
            }
            Op::Pop => {
                stack.pop();
            }
            Op::Dup => {
                let t = *stack.last()?;
                stack.push(t);
            }
            Op::Swap => {
                let len = stack.len();
                stack.swap(len - 1, len - 2);
            }
            Op::Nop | Op::Debug { .. } | Op::DebugLine { .. } | Op::DebugFile { .. } => {}
            Op::Equals | Op::StrictEquals => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                if a != Ty::Num || b != Ty::Num {
                    return None;
                }
                stack.push(Ty::Bool);
            }
            Op::LessThan | Op::LessEquals | Op::GreaterThan | Op::GreaterEquals => {
                stack.pop();
                stack.pop();
                stack.push(Ty::Bool);
            }
            Op::Not => {
                stack.pop();
                stack.push(Ty::Bool);
            }
            Op::IfTrue { offset } | Op::IfFalse { offset } => {
                stack.pop();
                succ.push(*offset);
            }
            Op::Jump { offset } => {
                succ.push(*offset);
                falls = false;
            }
            Op::PopJump { offset } => {
                stack.pop();
                succ.push(*offset);
                falls = false;
            }
            Op::ReturnValue { .. } => {
                stack.pop();
                falls = false;
            }
            _ => {
                let (pops, pushes) = effect(op)?;
                for _ in 0..pops {
                    stack.pop();
                }
                for _ in 0..pushes {
                    stack.push(Ty::Num);
                }
            }
        }
        if !succ.is_empty() || !falls {
            leaders[ip + 1] = true;
        }
        for &t in &succ {
            if t >= n {
                return None;
            }
            leaders[t] = true;
        }
        if falls {
            if ip + 1 >= n {
                return None;
            }
            succ.push(ip + 1);
        }
        for t in succ {
            match &mut entry[t] {
                Some(existing) => {
                    if existing.len() != stack.len() {
                        return None;
                    }
                    let mut changed = false;
                    for (e, s) in existing.iter_mut().zip(stack.iter()) {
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
                    *slot = Some(stack.clone());
                    work.push(t);
                }
            }
        }
    }

    let block_starts: Vec<usize> = (0..n).filter(|&i| leaders[i]).collect();
    Some(Analysis {
        entry,
        block_starts,
    })
}

struct Code {
    bytes: Vec<u8>,
}

impl Code {
    fn op(&mut self, b: u8) -> &mut Self {
        self.bytes.push(b);
        self
    }
    fn u32(&mut self, mut v: u32) -> &mut Self {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                self.bytes.push(byte);
                return self;
            }
            self.bytes.push(byte | 0x80);
        }
    }
    fn i32(&mut self, mut v: i32) -> &mut Self {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            let done = (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0);
            if done {
                self.bytes.push(byte);
                return self;
            }
            self.bytes.push(byte | 0x80);
        }
    }
    fn get(&mut self, l: u32) -> &mut Self {
        self.op(0x20).u32(l)
    }
    fn set(&mut self, l: u32) -> &mut Self {
        self.op(0x21).u32(l)
    }
    fn f64c(&mut self, v: f64) -> &mut Self {
        self.op(0x44);
        self.bytes.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn i32c(&mut self, v: i32) -> &mut Self {
        self.op(0x41).i32(v)
    }
    fn toi32(&mut self) -> &mut Self {
        self.op(0x10).u32(0)
    }
    fn truthy(&mut self, l: u32) -> &mut Self {
        self.get(l)
            .get(l)
            .op(0x61)
            .get(l)
            .f64c(0.0)
            .op(0x62)
            .op(0x71)
    }
}

const F64: u8 = 0x7c;
const I32: u8 = 0x7f;

fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    let mut c = Code { bytes: Vec::new() };
    c.u32(body.len() as u32);
    out.extend_from_slice(&c.bytes);
    out.extend_from_slice(body);
}

fn toi32_body() -> Vec<u8> {
    let mut c = Code { bytes: Vec::new() };
    c.u32(1).u32(1).op(F64);
    c.get(0).op(0x9d).op(0x22).u32(1);
    c.op(0x99).f64c(2147483648.0).op(0x63).op(0x04).op(0x40);
    c.get(1).op(0xaa).op(0x0f);
    c.op(0x0b);
    c.get(1)
        .get(1)
        .op(0xa1)
        .f64c(0.0)
        .op(0x62)
        .op(0x04)
        .op(0x40);
    c.i32c(0).op(0x0f);
    c.op(0x0b);
    c.get(1)
        .get(1)
        .f64c(1.0 / 4294967296.0)
        .op(0xa2)
        .op(0x9c)
        .f64c(4294967296.0)
        .op(0xa2)
        .op(0xa1);
    c.op(0xb0).op(0xa7);
    c.op(0x0b);
    c.bytes
}

fn generate(
    ops: &[Op<'_>],
    an: &Analysis,
    num_params: u32,
    num_locals: u32,
    max_stack: u32,
) -> Option<Vec<u8>> {
    let local = |i: u32| i - 1;
    let extra_locals = num_locals - 1 - num_params;
    let slot_base = num_locals - 1;
    let slot = |k: usize| slot_base + k as u32;
    let pc = slot_base + max_stack;
    let budget = pc + 1;
    let nblocks = an.block_starts.len() as u32;
    let mut block_of = vec![0u32; ops.len()];
    for (b, &start) in an.block_starts.iter().enumerate() {
        let end = an.block_starts.get(b + 1).copied().unwrap_or(ops.len());
        for entry in &mut block_of[start..end] {
            *entry = b as u32;
        }
    }

    let mut c = Code { bytes: Vec::new() };
    let mut groups = 0u32;
    if extra_locals + max_stack > 0 {
        groups += 1;
    }
    groups += 1;
    c.u32(groups);
    if extra_locals + max_stack > 0 {
        c.u32(extra_locals + max_stack).op(F64);
    }
    c.u32(2).op(I32);

    for i in 0..extra_locals {
        c.f64c(f64::NAN).set(num_params + i);
    }
    c.i32c(0).set(pc);
    c.i32c(LOOP_BUDGET).set(budget);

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
            let Some(types) = &an.entry[ip] else {
                continue;
            };
            let d = types.len();
            match &ops[ip] {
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
                | Op::DebugFile { .. } => {}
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
                    c.get(local(*index)).set(slot(d));
                }
                Op::SetLocal { index } | Op::StoreLocal { index } => {
                    c.get(slot(d - 1)).set(local(*index));
                }
                Op::Kill { index } => {
                    c.f64c(f64::NAN).set(local(*index));
                }
                Op::IncLocal { index } | Op::DecLocal { index } => {
                    let o = if matches!(ops[ip], Op::IncLocal { .. }) {
                        0xa0
                    } else {
                        0xa1
                    };
                    c.get(local(*index)).f64c(1.0).op(o).set(local(*index));
                }
                Op::IncLocalI { index } | Op::DecLocalI { index } => {
                    let o = if matches!(ops[ip], Op::IncLocalI { .. }) {
                        0x6a
                    } else {
                        0x6b
                    };
                    c.get(local(*index))
                        .toi32()
                        .i32c(1)
                        .op(o)
                        .op(0xb7)
                        .set(local(*index));
                }
                Op::Add { .. } | Op::Subtract { .. } | Op::Multiply | Op::Divide => {
                    let o = match ops[ip] {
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
                    let (o, conv) = match ops[ip] {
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
                    let o = match ops[ip] {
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
                    let o = if matches!(ops[ip], Op::Increment) {
                        0xa0
                    } else {
                        0xa1
                    };
                    c.get(slot(d - 1)).f64c(1.0).op(o).set(slot(d - 1));
                }
                Op::IncrementI | Op::DecrementI => {
                    let o = if matches!(ops[ip], Op::IncrementI) {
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
                    c.truthy(slot(d - 1)).op(0x45).op(0xb8).set(slot(d - 1));
                }
                Op::BitNot => {
                    c.get(slot(d - 1))
                        .toi32()
                        .i32c(-1)
                        .op(0x73)
                        .op(0xb7)
                        .set(slot(d - 1));
                }
                Op::CoerceD => {
                    if types[d - 1] != Ty::Num && types[d - 1] != Ty::Bool {
                        return None;
                    }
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
                    c.truthy(slot(d - 1));
                    if matches!(ops[ip], Op::IfFalse { .. }) {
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
                _ => return None,
            }
        }
    }
    c.op(0x0b).op(0x00).op(0x0b);
    let main_body = c.bytes;

    let mut module = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let mut types = Code { bytes: Vec::new() };
    types.u32(2);
    types.op(0x60).u32(1).op(F64).u32(1).op(I32);
    types.op(0x60).u32(num_params);
    for _ in 0..num_params {
        types.op(F64);
    }
    types.u32(1).op(F64);
    section(&mut module, 1, &types.bytes);
    section(&mut module, 3, &[2, 0, 1]);
    section(&mut module, 7, &[1, 1, b'f', 0x00, 1]);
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

fn compile<'gc>(method: Method<'gc>, activation: &mut Activation<'_, 'gc>) -> Option<u32> {
    if method.is_variadic() || method.is_function() {
        return None;
    }
    let flags = method.method().flags;
    if flags.intersects(AbcMethodFlags::NEED_ACTIVATION | AbcMethodFlags::SET_DXNS) {
        return None;
    }
    let info = method.try_verified_info()?;
    if !info.exceptions.is_empty() {
        return None;
    }
    let params = method.resolved_param_config();
    if params.len() > 8 {
        return None;
    }
    for param in params {
        num_kind(activation, param.param_type)?;
    }
    num_kind(activation, method.resolved_return_type())?;
    let body = method.body()?;
    let num_locals = body.num_locals;
    let num_params = params.len() as u32;
    if num_locals < num_params + 1 {
        return None;
    }
    let ops = info.parsed_code.as_slice();
    let an = analyze(ops, num_locals as usize)?;
    let max_stack = an
        .entry
        .iter()
        .flatten()
        .map(|s| s.len() + 1)
        .max()
        .unwrap_or(1) as u32;
    let wasm = generate(ops, &an, num_params, num_locals, max_stack)?;
    BACKEND.with(|b| {
        b.borrow()
            .as_ref()
            .and_then(|backend| backend.instantiate(&wasm))
    })
}
