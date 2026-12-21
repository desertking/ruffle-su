use crate::avm2::activation::Activation;
use crate::avm2::class::Class;
use crate::avm2::error::Error;
use crate::avm2::function::FunctionArgs;
use crate::avm2::method::Method;
use crate::avm2::object::{Object, ScriptObjectData, ScriptObjectWrapper, TObject};
use crate::avm2::op::Op;
use crate::avm2::value::Value;
use gc_arena::{Gc, Mutation};
use std::cell::{Cell, RefCell, UnsafeCell};
use swf::avm2::types::MethodFlags as AbcMethodFlags;

pub trait JitBackend {
    fn instantiate(&self, wasm: &[u8]) -> Option<u32>;
    fn call(&self, handle: u32, args: &[f64]) -> Option<f64>;
    fn shares_memory(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug)]
struct MemLayout {
    slots_ptr: u32,
    value_size: u32,
    tags: Vec<(u32, u8, u8)>,
    num_off: u32,
    int_off: u32,
}

fn value_bytes(v: Value<'_>) -> Vec<u8> {
    let size = std::mem::size_of::<Value>();
    let mut buf = std::mem::MaybeUninit::<Value>::zeroed();
    unsafe {
        buf.as_mut_ptr().write(v);
        let p = buf.as_ptr() as *const u8;
        (0..size)
            .map(|i| std::ptr::read_volatile(p.add(i)))
            .collect()
    }
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    (0..=hay.len().saturating_sub(needle.len()))
        .filter(|&k| &hay[k..k + needle.len()] == needle)
        .collect()
}

fn probe_layout() -> Option<MemLayout> {
    if std::mem::size_of::<usize>() != 4 {
        return None;
    }
    let size = std::mem::size_of::<Value>();
    if std::mem::size_of::<gc_arena::lock::Lock<Value>>() != size {
        return None;
    }
    let n1 = value_bytes(Value::Number(1.5));
    let n2 = value_bytes(Value::Number(-2.25));
    let i1 = value_bytes(Value::Integer(5));
    let i2 = value_bytes(Value::Integer(-7));
    let others = [
        value_bytes(Value::Null),
        value_bytes(Value::Undefined),
        value_bytes(Value::Bool(true)),
        value_bytes(Value::Bool(false)),
    ];
    let tag_pos: Vec<usize> = (0..size)
        .filter(|&k| n1[k] == n2[k] && i1[k] == i2[k] && n1[k] != i1[k])
        .collect();
    if tag_pos.is_empty() || tag_pos.len() > 4 {
        return None;
    }
    for o in &others {
        if tag_pos.iter().all(|&k| o[k] == n1[k]) || tag_pos.iter().all(|&k| o[k] == i1[k]) {
            return None;
        }
    }
    let num_off = *find_bytes(&n1, &1.5f64.to_le_bytes())
        .iter()
        .find(|&&k| find_bytes(&n2, &(-2.25f64).to_le_bytes()).contains(&k))?;
    let int_off = *find_bytes(&i1, &5i32.to_le_bytes())
        .iter()
        .find(|&&k| find_bytes(&i2, &(-7i32).to_le_bytes()).contains(&k))?;
    for &k in &tag_pos {
        if (num_off..num_off + 8).contains(&k) || (int_off..int_off + 4).contains(&k) {
            return None;
        }
    }
    let probe: Box<[u32]> = vec![11, 22, 33].into_boxed_slice();
    let data = probe.as_ptr() as usize;
    let raw: [usize; 2] = unsafe { std::mem::transmute::<Box<[u32]>, [usize; 2]>(probe) };
    let ptr_index = raw.iter().position(|&w| w == data)?;
    if raw[1 - ptr_index] != 3 {
        return None;
    }
    let _ = unsafe { std::mem::transmute::<[usize; 2], Box<[u32]>>(raw) };
    Some(MemLayout {
        slots_ptr: (crate::avm2::object::SLOTS_FIELD_OFFSET + ptr_index * 4) as u32,
        value_size: size as u32,
        tags: tag_pos.iter().map(|&k| (k as u32, n1[k], i1[k])).collect(),
        num_off: num_off as u32,
        int_off: int_off as u32,
    })
}

thread_local! {
    static LAYOUT: Option<MemLayout> = probe_layout();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RetKind {
    Void,
    Num,
    Bool,
    Obj,
}

#[derive(Clone, Copy)]
struct Entry {
    object: Object<'static>,
    base: f64,
}

impl Entry {
    fn new(object: Object<'_>) -> Self {
        let object = erase(object);
        Entry {
            object,
            base: Gc::as_ptr(object.gc_base()) as usize as f64,
        }
    }
}

fn base_of(handle: f64) -> Option<ScriptObjectWrapper<'static>> {
    if handle > 0.0 {
        let ptr = handle as usize as *const ScriptObjectData<'static>;
        Some(ScriptObjectWrapper(unsafe { Gc::from_ptr(ptr) }))
    } else {
        None
    }
}

fn find_object(rt: &Runtime, handle: f64) -> Option<Object<'static>> {
    rt.objects
        .iter()
        .rev()
        .find(|e| e.base == handle)
        .map(|e| e.object)
}

struct Runtime {
    objects: Vec<Entry>,
    spare: Vec<Entry>,
    activation: *mut (),
    call_args: Vec<(u32, f64)>,
    error: Option<Error<'static>>,
    mc: *const Mutation<'static>,
    deopt: Option<(u32, Vec<(u32, f64)>)>,
    bad: bool,
}

thread_local! {
    static BACKEND: RefCell<Option<Box<dyn JitBackend>>> = const { RefCell::new(None) };
    static STATS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    static RET_KINDS: RefCell<Vec<(RetKind, bool)>> = const { RefCell::new(Vec::new()) };
    static RUNTIME: UnsafeCell<Runtime> = const {
        UnsafeCell::new(Runtime {
            objects: Vec::new(),
            spare: Vec::new(),
            activation: std::ptr::null_mut(),
            call_args: Vec::new(),
            error: None,
            mc: std::ptr::null(),
            deopt: None,
            bad: false,
        })
    };
    static DEOPTS: Cell<u32> = const { Cell::new(0) };
    static GEN_IP: Cell<usize> = const { Cell::new(0) };
    static CONSTS: RefCell<Vec<Vec<Object<'static>>>> = const { RefCell::new(Vec::new()) };
}

fn with_runtime<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RUNTIME.with(|rt| f(unsafe { &mut *rt.get() }))
}

const MAX_OBJECTS: usize = 1 << 20;

pub fn set_jit_backend(backend: Option<Box<dyn JitBackend>>) {
    BACKEND.with(|b| *b.borrow_mut() = backend);
}

type BackendFactory = fn() -> Box<dyn JitBackend>;

static FACTORY: std::sync::OnceLock<(BackendFactory, u16, i32)> = std::sync::OnceLock::new();

pub fn set_jit_backend_factory(factory: BackendFactory, threshold: u16, loop_budget: i32) {
    let _ = FACTORY.set((factory, threshold, loop_budget));
}

fn threshold() -> u16 {
    FACTORY.get().map(|f| f.1).unwrap_or(THRESHOLD)
}

fn loop_budget() -> i32 {
    FACTORY.get().map(|f| f.2).unwrap_or(LOOP_BUDGET)
}

fn has_backend() -> bool {
    BACKEND.with(|b| {
        let mut b = b.borrow_mut();
        if b.is_none()
            && let Some((factory, _, _)) = FACTORY.get()
        {
            *b = Some(factory());
        }
        b.is_some()
    })
}

pub fn jit_stats() -> (u32, u32) {
    STATS.with(|s| s.get())
}

pub fn jit_deopts() -> u32 {
    DEOPTS.with(|d| d.get())
}

pub fn helper_get_num(handle: f64, slot: u32) -> f64 {
    with_runtime(|rt| {
        let Some(base) = base_of(handle) else {
            rt.bad = true;
            return f64::NAN;
        };
        match base.get_slot(slot as usize) {
            Value::Number(n) => n,
            Value::Integer(i) => i as f64,
            Value::Bool(b) => b as u8 as f64,
            _ => {
                rt.bad = true;
                f64::NAN
            }
        }
    })
}

pub fn helper_get_obj(handle: f64, slot: u32) -> f64 {
    with_runtime(|rt| {
        let Some(base) = base_of(handle) else {
            return -2.0;
        };
        match base.get_slot(slot as usize) {
            Value::Null => -1.0,
            Value::Object(o) => {
                if rt.objects.len() >= MAX_OBJECTS {
                    return -2.0;
                }
                let entry = Entry::new(o);
                rt.objects.push(entry);
                entry.base
            }
            _ => -2.0,
        }
    })
}

pub fn helper_set(handle: f64, slot: u32, value: f64, kind: u32) {
    with_runtime(|rt| {
        let Some(base) = base_of(handle) else {
            rt.bad = true;
            return;
        };
        let value = match kind {
            0 => Value::Number(value),
            1 => Value::Integer(value as i32),
            4 => Value::from(value as u32),
            2 => {
                if value < 0.0 {
                    Value::Null
                } else if let Some(o) = find_object(rt, value) {
                    Value::Object(o)
                } else {
                    rt.bad = true;
                    return;
                }
            }
            _ => Value::Bool(value != 0.0),
        };
        if rt.mc.is_null() {
            rt.bad = true;
            return;
        }
        let mc = unsafe { &*rt.mc };
        base.set_slot(slot as usize, value, mc);
    })
}

pub fn helper_arg(kind: u32, value: f64) {
    with_runtime(|rt| rt.call_args.push((kind, value)));
}

pub fn helper_status() -> i32 {
    with_runtime(|rt| rt.error.is_some() as i32)
}

pub fn helper_call(handle: f64, disp: u32, ret: u32) -> f64 {
    let prepared = with_runtime(|rt| {
        let raw = std::mem::take(&mut rt.call_args);
        let receiver = find_object(rt, handle)?;
        let args: Vec<Value<'static>> = raw
            .iter()
            .map(|&(kind, v)| to_value(&rt.objects, kind, v))
            .collect();
        if rt.activation.is_null() {
            return None;
        }
        Some((receiver, args, rt.activation))
    });
    let Some((receiver, args, activation)) = prepared else {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    };
    let activation = unsafe { &mut *(activation as *mut Activation<'static, 'static>) };
    let result = Value::Object(receiver).call_method_with_args(
        disp as usize,
        FunctionArgs::from_slice(&args),
        activation,
    );
    with_runtime(|rt| match result {
        Err(e) => {
            rt.error = Some(e);
            0.0
        }
        Ok(v) => match ret {
            0 => match v {
                Value::Number(n) => n,
                Value::Integer(i) => i as f64,
                _ => {
                    rt.bad = true;
                    f64::NAN
                }
            },
            1 => match v {
                Value::Bool(b) => b as u8 as f64,
                _ => {
                    rt.bad = true;
                    0.0
                }
            },
            2 => match v {
                Value::Object(o) => {
                    let entry = Entry::new(o);
                    rt.objects.push(entry);
                    entry.base
                }
                _ => -1.0,
            },
            _ => 0.0,
        },
    })
}

pub fn helper_deopt_begin(ip: u32) {
    with_runtime(|rt| rt.deopt = Some((ip, Vec::new())));
}

pub fn helper_deopt_val(kind: u32, value: f64) {
    with_runtime(|rt| {
        if let Some((_, values)) = &mut rt.deopt {
            values.push((kind, value));
        }
    });
}

pub enum JitOutcome<'gc> {
    NotHandled,
    Done(Value<'gc>),
    Resume {
        ip: usize,
        locals: Vec<Value<'gc>>,
        stack: Vec<Value<'gc>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JitState {
    Counting(u16),
    Failed,
    Compiled(u32),
}

const THRESHOLD: u16 = 32;
const LOOP_BUDGET: i32 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumKind {
    Number,
    Int,
    Uint,
}

fn num_kind<'gc>(
    activation: &mut Activation<'_, 'gc>,
    class: Option<Class<'gc>>,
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

fn is_object_class<'gc>(activation: &mut Activation<'_, 'gc>, class: Class<'gc>) -> bool {
    let defs = activation.avm2().class_defs();
    class != defs.object
        && class != defs.number
        && class != defs.int
        && class != defs.uint
        && class != defs.boolean
        && class != defs.string
        && class != defs.void
}

fn erase(o: Object<'_>) -> Object<'static> {
    unsafe { std::mem::transmute::<Object<'_>, Object<'static>>(o) }
}

fn unerase<'gc>(o: Object<'static>) -> Object<'gc> {
    unsafe { std::mem::transmute::<Object<'static>, Object<'gc>>(o) }
}

fn to_value<'gc>(objects: &[Entry], kind: u32, v: f64) -> Value<'gc> {
    match kind {
        0 => Value::Number(v),
        1 => Value::Bool(v != 0.0),
        2 => {
            if v < 0.0 {
                Value::Null
            } else {
                objects
                    .iter()
                    .rev()
                    .find(|e| e.base == v)
                    .map(|e| Value::Object(unerase(e.object)))
                    .unwrap_or(Value::Null)
            }
        }
        _ => Value::Undefined,
    }
}

pub fn try_exec<'gc>(
    method: Method<'gc>,
    receiver: Value<'gc>,
    arguments: FunctionArgs<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Result<JitOutcome<'gc>, Error<'gc>> {
    let handle = match method.jit_state() {
        JitState::Failed => return Ok(JitOutcome::NotHandled),
        JitState::Counting(n) => {
            if n < threshold() {
                method.set_jit_state(JitState::Counting(n + 1));
                return Ok(JitOutcome::NotHandled);
            }
            if method.try_verified_info().is_none() {
                return Ok(JitOutcome::NotHandled);
            }
            let compiled = if has_backend() {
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
                    return Ok(JitOutcome::NotHandled);
                }
            }
        }
        JitState::Compiled(handle) => handle,
    };

    let Some((ret_kind, makes_calls)) =
        RET_KINDS.with(|r| r.borrow().get(handle as usize).copied())
    else {
        return Ok(JitOutcome::NotHandled);
    };
    let Value::Object(this) = receiver else {
        return Ok(JitOutcome::NotHandled);
    };
    if let Some(class) = method.bound_class()
        && !receiver.is_of_type(class)
    {
        return Ok(JitOutcome::NotHandled);
    }

    let params = method.resolved_param_config();
    if arguments.len() != params.len() || params.len() > 8 {
        return Ok(JitOutcome::NotHandled);
    }
    let mut objects: Vec<Entry> = with_runtime(|rt| std::mem::take(&mut rt.spare));
    objects.clear();
    let this_entry = Entry::new(this);
    objects.push(this_entry);
    CONSTS.with(|c| {
        if let Some(list) = c.borrow().get(handle as usize) {
            objects.extend(list.iter().map(|o| Entry::new(*o)));
        }
    });
    let mut args = [0.0f64; 9];
    args[0] = this_entry.base;
    for (i, (arg, param)) in arguments.iter().zip(params.iter()).enumerate() {
        let slot = &mut args[i + 1];
        match num_kind(activation, param.param_type) {
            Some(kind) => {
                let raw = match arg {
                    Value::Number(n) => n,
                    Value::Integer(n) => n as f64,
                    _ => return Ok(JitOutcome::NotHandled),
                };
                *slot = match kind {
                    NumKind::Number => raw,
                    NumKind::Int => to_i32(raw) as f64,
                    NumKind::Uint => to_i32(raw) as u32 as f64,
                };
            }
            None => {
                let Some(class) = param.param_type else {
                    return Ok(JitOutcome::NotHandled);
                };
                match arg {
                    Value::Null => *slot = -1.0,
                    Value::Object(o) if arg.is_of_type(class) => {
                        let entry = Entry::new(o);
                        objects.push(entry);
                        *slot = entry.base;
                    }
                    _ => return Ok(JitOutcome::NotHandled),
                }
            }
        }
    }

    let mc: *const Mutation<'gc> = activation.gc();
    let act_ptr = activation as *mut Activation<'_, 'gc> as *mut ();
    let previous = with_runtime(|rt| {
        (
            std::mem::replace(&mut rt.objects, objects),
            std::mem::replace(&mut rt.mc, mc.cast::<Mutation<'static>>()),
            std::mem::replace(&mut rt.activation, act_ptr),
            rt.deopt.take(),
            std::mem::take(&mut rt.bad),
            rt.error.take(),
            std::mem::take(&mut rt.call_args),
        )
    });
    let backend = BACKEND.with(|b| {
        b.borrow()
            .as_ref()
            .map(|b| b.as_ref() as *const dyn JitBackend)
    });
    if makes_calls {
        activation.context.avm2.push_call(activation.gc(), method);
    }
    let result =
        backend.and_then(|backend| unsafe { &*backend }.call(handle, &args[..params.len() + 1]));
    if makes_calls {
        activation.context.avm2.pop_call(activation.gc());
    }
    let (objects, deopt, bad, error) = with_runtime(|rt| {
        let objects = std::mem::replace(&mut rt.objects, previous.0);
        rt.mc = previous.1;
        rt.activation = previous.2;
        let deopt = std::mem::replace(&mut rt.deopt, previous.3);
        let bad = std::mem::replace(&mut rt.bad, previous.4);
        let error = std::mem::replace(&mut rt.error, previous.5);
        rt.call_args = previous.6;
        (objects, deopt, bad, error)
    });
    if bad {
        method.set_jit_state(JitState::Failed);
    }
    if let Some(error) = error {
        with_runtime(|rt| rt.spare = objects);
        let error = unsafe { std::mem::transmute::<Error<'static>, Error<'gc>>(error) };
        return Err(error);
    }
    let Some(result) = result else {
        method.set_jit_state(JitState::Failed);
        return Ok(JitOutcome::NotHandled);
    };

    if let Some((ip, values)) = deopt {
        DEOPTS.with(|d| d.set(d.get() + 1));
        tracing::debug!("su-jit: deopt at ip {}", ip);
        let num_locals = method.body().map(|b| b.num_locals as usize).unwrap_or(0);
        let mut locals = Vec::with_capacity(num_locals);
        let mut stack = Vec::new();
        for (i, (kind, v)) in values.into_iter().enumerate() {
            let value = to_value(&objects, kind, v);
            if i < num_locals {
                locals.push(value);
            } else {
                stack.push(value);
            }
        }
        with_runtime(|rt| rt.spare = objects);
        return Ok(JitOutcome::Resume {
            ip: ip as usize,
            locals,
            stack,
        });
    }

    let value = match ret_kind {
        RetKind::Void => Value::Undefined,
        RetKind::Num => Value::Number(result),
        RetKind::Bool => Value::Bool(result != 0.0),
        RetKind::Obj => to_value(&objects, 2, result),
    };
    with_runtime(|rt| rt.spare = objects);
    if ret_kind == RetKind::Void {
        return Ok(JitOutcome::Done(value));
    }
    match method.resolved_return_type() {
        Some(class) => Ok(JitOutcome::Done(value.coerce_to_type(activation, class)?)),
        None => Ok(JitOutcome::Done(value)),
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
enum Ty<'gc> {
    Num,
    Bool,
    Obj(Class<'gc>),
    Const(u16),
    Null,
    Undef,
    Mixed,
}

impl Ty<'_> {
    fn numeric(self) -> bool {
        matches!(self, Ty::Num | Ty::Bool)
    }
    fn objectish(self) -> bool {
        matches!(self, Ty::Obj(_) | Ty::Null | Ty::Const(_))
    }
    fn kind(self) -> Option<u32> {
        match self {
            Ty::Num => Some(0),
            Ty::Bool => Some(1),
            Ty::Obj(_) | Ty::Null | Ty::Const(_) => Some(2),
            Ty::Undef => Some(3),
            Ty::Mixed => None,
        }
    }
}

fn join<'gc>(a: Ty<'gc>, b: Ty<'gc>) -> Ty<'gc> {
    match (a, b) {
        _ if a == b => a,
        (Ty::Obj(c), Ty::Null) | (Ty::Null, Ty::Obj(c)) => Ty::Obj(c),
        _ => Ty::Mixed,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotKind<'gc> {
    Number,
    Int,
    Uint,
    Bool,
    Obj(Class<'gc>),
}

#[derive(Clone, PartialEq, Debug)]
struct St<'gc> {
    locals: Vec<Ty<'gc>>,
    stack: Vec<Ty<'gc>>,
}

struct Analysis<'gc> {
    entry: Vec<Option<St<'gc>>>,
    slots: Vec<Option<SlotKind<'gc>>>,
    calls: Vec<Option<u32>>,
    consts: Vec<Object<'gc>>,
    block_starts: Vec<usize>,
    ret: Option<RetKind>,
}

fn slot_kind<'gc>(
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

type Native = crate::avm2::method::NativeMethodImpl;

fn natives() -> [(Native, u8); 18] {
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

fn native_id(method: Native) -> Option<u32> {
    natives()
        .iter()
        .position(|(f, _)| std::ptr::fn_addr_eq(*f, method))
        .map(|i| i as u32)
}

pub fn helper_native(id: u32) -> f64 {
    let prepared = with_runtime(|rt| {
        let args: Vec<Value<'static>> = std::mem::take(&mut rt.call_args)
            .iter()
            .map(|&(kind, v)| to_value(&rt.objects, kind, v))
            .collect();
        (!rt.activation.is_null()).then_some((args, rt.activation))
    });
    let Some((args, activation)) = prepared else {
        with_runtime(|rt| rt.bad = true);
        return f64::NAN;
    };
    let Some(&(f, _)) = natives().get(id as usize) else {
        with_runtime(|rt| rt.bad = true);
        return f64::NAN;
    };
    let activation = unsafe { &mut *(activation as *mut Activation<'static, 'static>) };
    match f(
        activation,
        Value::Undefined,
        FunctionArgs::from_slice(&args),
    ) {
        Ok(Value::Number(n)) => n,
        Ok(Value::Integer(i)) => i as f64,
        _ => {
            with_runtime(|rt| rt.bad = true);
            f64::NAN
        }
    }
}

fn identity_comparable<'gc>(activation: &mut Activation<'_, 'gc>, t: Ty<'gc>) -> bool {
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

fn read_ty(kind: SlotKind<'_>) -> Ty<'_> {
    match kind {
        SlotKind::Number | SlotKind::Int | SlotKind::Uint => Ty::Num,
        SlotKind::Bool => Ty::Bool,
        SlotKind::Obj(c) => Ty::Obj(c),
    }
}

fn can_write<'gc>(kind: SlotKind<'gc>, value: Ty<'gc>) -> bool {
    match kind {
        SlotKind::Number | SlotKind::Int | SlotKind::Bool | SlotKind::Uint => value.numeric(),
        SlotKind::Obj(c) => match value {
            Ty::Null => true,
            Ty::Obj(v) => v.has_class_in_chain(c),
            _ => false,
        },
    }
}

fn liveness(ops: &[Op<'_>], num_locals: usize) -> Vec<Vec<bool>> {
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
                Op::GetLocal { index }
                | Op::IncLocal { index }
                | Op::IncLocalI { index }
                | Op::DecLocal { index }
                | Op::DecLocalI { index } => {
                    if let Some(l) = out.get_mut(*index as usize) {
                        *l = true;
                    }
                }
                Op::GetLocalSlot { local, .. } => {
                    if let Some(l) = out.get_mut(*local as usize) {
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

fn analyze<'gc>(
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
                let k = slot_kind(
                    activation,
                    &consts,
                    st.locals[*local as usize],
                    *slot as usize,
                )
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
        self.op(0x10).u32(F_TOI32)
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

const F_GET_NUM: u32 = 0;
const F_GET_OBJ: u32 = 1;
const F_SET: u32 = 2;
const F_DEOPT_BEGIN: u32 = 3;
const F_DEOPT_VAL: u32 = 4;
const F_ARG: u32 = 5;
const F_CALL: u32 = 6;
const F_STATUS: u32 = 7;
const F_NATIVE: u32 = 8;
const F_TOI32: u32 = 9;

struct Layout {
    slot_base: u32,
    pc: u32,
    budget: u32,
}

impl Layout {
    fn slot(&self, k: usize) -> u32 {
        self.slot_base + k as u32
    }
}

fn emit_deopt(c: &mut Code, l: &Layout, ip: usize, st: &St<'_>) -> Option<()> {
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

fn emit_null_check(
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

fn emit_sentinel_check(c: &mut Code, l: &Layout, ip: usize, st: &St<'_>, local: u32) -> Option<()> {
    c.get(local).f64c(-1.5).op(0x63).op(0x04).op(0x40);
    emit_deopt(c, l, ip, st)?;
    c.op(0x0b);
    Some(())
}

fn emit_slots_addr(c: &mut Code, m: &MemLayout, recv: u32, addr: u32) {
    c.get(recv)
        .op(0xab)
        .op(0x28)
        .u32(0)
        .u32(m.slots_ptr)
        .set(addr);
}

fn emit_tag_test(c: &mut Code, m: &MemLayout, addr: u32, base: u32, int: bool) {
    for (i, &(off, num_tag, int_tag)) in m.tags.iter().enumerate() {
        let tag = if int { int_tag } else { num_tag };
        c.get(addr)
            .op(0x2d)
            .u32(0)
            .u32(base + off)
            .i32c(tag as i32)
            .op(0x46);
        if i > 0 {
            c.op(0x71);
        }
    }
}

fn emit_inline_num_load(c: &mut Code, m: &MemLayout, recv: u32, slot: u32, addr: u32) {
    let base = slot * m.value_size;
    emit_slots_addr(c, m, recv, addr);
    emit_tag_test(c, m, addr, base, false);
    c.op(0x04).op(F64);
    c.get(addr).op(0x2b).u32(0).u32(base + m.num_off);
    c.op(0x05);
    emit_tag_test(c, m, addr, base, true);
    c.op(0x04).op(F64);
    c.get(addr).op(0x28).u32(0).u32(base + m.int_off).op(0xb7);
    c.op(0x05);
    c.get(recv).i32c(slot as i32).op(0x10).u32(F_GET_NUM);
    c.op(0x0b);
    c.op(0x0b);
}

fn emit_inline_store(
    c: &mut Code,
    m: &MemLayout,
    recv: u32,
    value: u32,
    slot: u32,
    addr: u32,
    int: bool,
) {
    let base = slot * m.value_size;
    emit_slots_addr(c, m, recv, addr);
    if int {
        c.get(addr)
            .get(value)
            .toi32()
            .op(0x36)
            .u32(0)
            .u32(base + m.int_off);
    } else {
        c.get(addr).get(value).op(0x39).u32(0).u32(base + m.num_off);
    }
    for &(off, num_tag, int_tag) in &m.tags {
        let tag = if int { int_tag } else { num_tag };
        c.get(addr).i32c(tag as i32).op(0x3a).u32(0).u32(base + off);
    }
}

fn emit_truthy(c: &mut Code, local: u32, ty: Ty<'_>) -> Option<()> {
    if ty.objectish() {
        c.get(local).f64c(0.0).op(0x66);
    } else if ty.numeric() {
        c.truthy(local);
    } else {
        return None;
    }
    Some(())
}

struct Cache {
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

fn vn_effect(op: &Op<'_>) -> (usize, usize) {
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

fn generate(
    ops: &[Op<'_>],
    an: &Analysis<'_>,
    num_params: u32,
    num_locals: u32,
    max_stack: u32,
    mem: Option<&MemLayout>,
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
    c.i32c(loop_budget()).set(budget);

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
            GEN_IP.with(|g| g.set(ip));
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
                Op::GetLocalSlot { .. } | Op::GetSlot { .. } => {
                    let k = an.slots[ip]?;
                    let (recv_local, recv_vn, recv_ty, s) = match op {
                        Op::GetLocalSlot { local, slot: s } => (
                            *local,
                            vc.locals[*local as usize],
                            st.locals[*local as usize],
                            *s,
                        ),
                        Op::GetSlot { index } => (
                            slot(d - 1),
                            *vc.stack.last()?,
                            st.stack[d - 1],
                            *index as u32,
                        ),
                        _ => return None,
                    };
                    let out = if matches!(op, Op::GetSlot { .. }) {
                        slot(d - 1)
                    } else {
                        slot(d)
                    };
                    if matches!(op, Op::GetSlot { .. }) {
                        vc.stack.pop();
                    }
                    if let Some((vn, t)) = vc.lookup(recv_vn, s) {
                        c.get(temp_base + t).set(out);
                        vc.stack.push(vn);
                        continue;
                    }
                    if !vc.checked.contains(&recv_vn) {
                        emit_null_check(&mut c, &l, ip, st, recv_local, recv_ty)?;
                        vc.checked.push(recv_vn);
                    }
                    let f = if matches!(k, SlotKind::Obj(_)) {
                        F_GET_OBJ
                    } else {
                        F_GET_NUM
                    };
                    let t = vc.temp();
                    match mem {
                        Some(m) if f == F_GET_NUM => {
                            emit_inline_num_load(&mut c, m, recv_local, s, addr);
                            c.set(temp_base + t);
                        }
                        _ => {
                            c.get(recv_local)
                                .i32c(s as i32)
                                .op(0x10)
                                .u32(f)
                                .set(temp_base + t);
                        }
                    }
                    if f == F_GET_OBJ {
                        emit_sentinel_check(&mut c, &l, ip, st, temp_base + t)?;
                    }
                    c.get(temp_base + t).set(out);
                    let vn = vc.fresh();
                    vc.loads.push((recv_vn, s, vn, t));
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
    imports.u32(if mem.is_some() { 10 } else { 9 });
    for (name, ty) in [
        (b'a', 2u32),
        (b'b', 2),
        (b'c', 3),
        (b'd', 4),
        (b'e', 5),
        (b'g', 5),
        (b'i', 6),
        (b'j', 7),
        (b'k', 8),
    ] {
        imports.u32(1).op(b'h').u32(1).op(name).op(0x00).u32(ty);
    }
    if mem.is_some() {
        imports
            .u32(1)
            .op(b'h')
            .u32(1)
            .op(b'm')
            .op(0x02)
            .op(0x00)
            .u32(0);
    }
    section(&mut module, 2, &imports.bytes);
    section(&mut module, 3, &[2, 0, 1]);
    section(&mut module, 7, &[1, 1, b'f', 0x00, 10]);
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
    let name = || {
        let mut w = crate::string::WString::new();
        crate::avm2::function::display_function(&mut w, method);
        w.to_utf8_lossy().to_string()
    };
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
    let body = method.body()?;
    let num_locals = body.num_locals;
    let num_params = params.len() as u32;
    if num_locals < num_params + 1 {
        return None;
    }
    let this_ty = match method.bound_class() {
        Some(class) if is_object_class(activation, class) => Ty::Obj(class),
        _ => Ty::Obj(activation.avm2().class_defs().object),
    };
    let mut init = vec![this_ty];
    for param in params {
        let t = match num_kind(activation, param.param_type) {
            Some(_) => Ty::Num,
            None => match param.param_type {
                Some(class) if is_object_class(activation, class) => Ty::Obj(class),
                _ => return None,
            },
        };
        init.push(t);
    }
    while init.len() < num_locals as usize {
        init.push(Ty::Undef);
    }
    let ops = info.parsed_code.as_slice();
    let an = match analyze(activation, ops, init) {
        Ok(an) => an,
        Err(why) => {
            tracing::debug!("su-jit: reject {}: {}", name(), why);
            return None;
        }
    };
    let ret = an.ret?;
    let makes_calls = ops
        .iter()
        .zip(an.calls.iter())
        .any(|(op, c)| c.is_some() && matches!(op, Op::CallMethod { .. }));
    let max_stack = an
        .entry
        .iter()
        .flatten()
        .map(|s| s.stack.len() + 1)
        .max()
        .unwrap_or(1) as u32;
    let shares_memory = BACKEND.with(|b| b.borrow().as_ref().is_some_and(|b| b.shares_memory()));
    let layout = if shares_memory {
        LAYOUT.with(|l| l.clone())
    } else {
        None
    };
    let Some(wasm) = generate(ops, &an, num_params, num_locals, max_stack, layout.as_ref()) else {
        let ip = GEN_IP.with(|g| g.get());
        tracing::debug!(
            "su-jit: reject {}: codegen at ip {} {:?} {:?}",
            name(),
            ip,
            ops.get(ip),
            an.entry.get(ip)
        );
        return None;
    };
    let handle = BACKEND.with(|b| {
        b.borrow()
            .as_ref()
            .and_then(|backend| backend.instantiate(&wasm))
    })?;
    tracing::info!("su-jit: compiled {} ({} bytes)", name(), wasm.len());
    RET_KINDS.with(|r| {
        let mut r = r.borrow_mut();
        if r.len() <= handle as usize {
            r.resize(handle as usize + 1, (RetKind::Void, false));
        }
        r[handle as usize] = (ret, makes_calls);
    });
    CONSTS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() <= handle as usize {
            c.resize(handle as usize + 1, Vec::new());
        }
        c[handle as usize] = an.consts.iter().map(|o| erase(*o)).collect();
    });
    Some(handle)
}
