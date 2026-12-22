use crate::avm2::Multiname;
use crate::avm2::activation::Activation;
use crate::avm2::class::Class;
use crate::avm2::error::Error;
use crate::avm2::function::FunctionArgs;
use crate::avm2::method::Method;
use crate::avm2::object::{Object, ScriptObjectData, ScriptObjectWrapper, TObject};
use crate::avm2::op::Op;
use crate::avm2::scope::ScopeChain;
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
    fn supports_direct_calls(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug)]
struct MemLayout {
    vtable_off: u32,
    slots_ptr: u32,
    value_size: u32,
    tags: Vec<(u32, u8, u8)>,
    bool_tags: Vec<(u32, u8)>,
    bool_off: u32,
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
    let (bt, bf) = (&others[2], &others[3]);
    let bool_payload: Vec<usize> = (0..size).filter(|&k| bt[k] != bf[k]).collect();
    if bool_payload.len() != 1 || bt[bool_payload[0]] != 1 || bf[bool_payload[0]] != 0 {
        return None;
    }
    let bool_off = bool_payload[0];
    let variants = [&n1, &i1, &others[0], &others[1], bt];
    let bool_tags: Vec<(u32, u8)> = (0..size)
        .filter(|&k| k != bool_off)
        .filter(|&k| n1[k] == n2[k] && i1[k] == i2[k] && bt[k] == bf[k])
        .filter(|&k| variants.iter().any(|v| v[k] != bt[k]))
        .map(|k| (k as u32, bt[k]))
        .collect();
    if bool_tags.is_empty()
        || bool_tags
            .iter()
            .any(|&(k, _)| (num_off..num_off + 8).contains(&(k as usize)))
    {
        return None;
    }
    let probe: Box<[u32]> = vec![11, 22, 33].into_boxed_slice();
    let data = probe.as_ptr() as usize;
    let raw: [usize; 2] = unsafe { std::mem::transmute::<Box<[u32]>, [usize; 2]>(probe) };
    let ptr_index = raw.iter().position(|&w| w == data)?;
    if raw[1 - ptr_index] != 3 {
        return None;
    }
    let _ = unsafe { std::mem::transmute::<[usize; 2], Box<[u32]>>(raw) };
    if std::mem::size_of::<gc_arena::lock::Lock<crate::avm2::vtable::VTable>>() != 4 {
        return None;
    }
    Some(MemLayout {
        vtable_off: crate::avm2::object::VTABLE_FIELD_OFFSET as u32,
        slots_ptr: (crate::avm2::object::SLOTS_FIELD_OFFSET + ptr_index * 4) as u32,
        value_size: size as u32,
        tags: tag_pos.iter().map(|&k| (k as u32, n1[k], i1[k])).collect(),
        num_off: num_off as u32,
        int_off: int_off as u32,
        bool_tags,
        bool_off: bool_off as u32,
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
    Any,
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

const CACHE_SIZE: usize = 4096;

type ObjCache = (u32, Vec<Option<(u32, Entry)>>);

fn cache_slot(base: f64) -> usize {
    ((base as usize) >> 3) & (CACHE_SIZE - 1)
}

fn remember(rt: &mut Runtime, entry: Entry) {
    if rt.objects.last().is_some_and(|e| e.base == entry.base) {
        return;
    }
    rt.objects.push(entry);
}

fn cache_only(entry: Entry) {
    OBJ_CACHE.with(|c| {
        let c = unsafe { &mut *c.get() };
        if c.1.is_empty() {
            c.1 = vec![None; CACHE_SIZE];
        }
        c.1[cache_slot(entry.base)] = Some((c.0, entry));
    });
}

fn cached(handle: f64) -> Option<Object<'static>> {
    OBJ_CACHE.with(|c| {
        let c = unsafe { &*c.get() };
        match c.1.get(cache_slot(handle)) {
            Some(Some((g, e))) if *g == c.0 && e.base == handle => Some(e.object),
            _ => None,
        }
    })
}

fn new_generation() {
    OBJ_CACHE.with(|c| {
        let c = unsafe { &mut *c.get() };
        c.0 = c.0.wrapping_add(1);
    });
}

fn find_object(rt: &Runtime, handle: f64) -> Option<Object<'static>> {
    if let Some(o) = cached(handle) {
        return Some(o);
    }
    let found = rt.objects.iter().rev().find(|e| e.base == handle).copied();
    if let Some(e) = found {
        cache_only(e);
        return Some(e.object);
    }
    global_const(handle)
}

fn global_const(handle: f64) -> Option<Object<'static>> {
    GLOBAL_CONSTS.with(|g| {
        g.borrow()
            .iter()
            .find(|e| e.base == handle)
            .map(|e| e.object)
    })
}

#[derive(Clone, Copy)]
enum ParamKind {
    Number,
    Other,
    Obj(Class<'static>),
    Star,
}

#[derive(Clone)]
struct DirectInfo {
    ok: bool,
    needs_frame: bool,
    movie: usize,
    ret: RetKind,
    params: Vec<ParamKind>,
}

type Forced = (
    Method<'static>,
    usize,
    Vec<Value<'static>>,
    Vec<Value<'static>>,
);

struct Site {
    args: Vec<Ty<'static>>,
    code: u32,
    movie: usize,
}

pub fn helper_resolve(handle: f64, disp: u32, site: u32) -> i32 {
    let Some(base) = base_of(handle) else {
        return -1;
    };
    let Some(method) = base.vtable().get_method(disp as usize) else {
        return -1;
    };
    let h = match method.jit_state() {
        JitState::Compiled(h) => h,
        JitState::Counting(_) => return -2,
        JitState::Failed => return -1,
    };
    let info = DIRECT.with(|d| d.borrow().get(h as usize).cloned());
    let Some(info) = info.filter(|i| i.ok) else {
        tracing::debug!("su-jit: callee not direct-safe {}", method_name(method));
        return -1;
    };
    let ok = SITES.with(|s| {
        let s = s.borrow();
        let Some(site) = s.get(site as usize) else {
            return false;
        };
        if site.args.len() != info.params.len() {
            return false;
        }
        if info.needs_frame && (site.movie != info.movie || !frame_direct()) {
            return false;
        }
        let ret_ok = match site.code {
            0 => info.ret == RetKind::Num,
            1 => info.ret == RetKind::Bool,
            3 => info.ret == RetKind::Void,
            _ => false,
        };
        ret_ok
            && site
                .args
                .iter()
                .zip(info.params.iter())
                .all(|(a, p)| match p {
                    ParamKind::Number => a.numeric(),
                    ParamKind::Obj(c) => match a {
                        Ty::Null => true,
                        Ty::Obj(ac) => ac.has_class_in_chain(*c),
                        _ => false,
                    },
                    ParamKind::Star => *a == Ty::Any,
                    ParamKind::Other => false,
                })
    });
    if !ok {
        tracing::debug!("su-jit: no direct call to {}", method_name(method));
    }
    if ok {
        h as i32 | ((info.needs_frame as i32) << 30)
    } else {
        -1
    }
}

pub fn helper_push_frame(handle: f64, disp: u32) -> f64 {
    let method = base_of(handle).and_then(|b| b.vtable().get_method(disp as usize));
    if let (Some(method), Some(activation)) = (method, activation_ptr()) {
        let mc = activation.gc();
        activation.context.avm2.push_call(mc, method);
    }
    0.0
}

pub fn helper_pop_frame() -> i32 {
    if let Some(activation) = activation_ptr() {
        let mc = activation.gc();
        activation.context.avm2.pop_call(mc);
    }
    0
}

fn frame_direct() -> bool {
    FRAME_DIRECT.with(|f| f.get())
}

pub fn set_jit_filter(filter: Option<String>) {
    FILTER.with(|f| *f.borrow_mut() = filter);
}

pub fn set_jit_frame_direct(on: bool) {
    FRAME_DIRECT.with(|f| f.set(on));
}

fn method_name(method: Method<'_>) -> String {
    let mut w = crate::string::WString::new();
    crate::avm2::function::display_function(&mut w, method);
    w.to_utf8_lossy().to_string()
}

pub fn helper_pending() -> i32 {
    with_runtime(|rt| rt.deopt.is_some() as i32)
}

pub fn helper_finish(handle: f64, disp: u32, site: u32) -> f64 {
    let code = SITES.with(|s| s.borrow().get(site as usize).map(|s| s.code));
    let receiver = with_runtime(|rt| find_object(rt, handle));
    let (Some(code), Some(receiver), Some(activation)) = (code, receiver, activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    };
    let Some(method) = receiver.vtable().get_method(disp as usize) else {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    };
    let num_locals = method.body().map(|b| b.num_locals as usize).unwrap_or(0);
    let num_params = method.resolved_param_config().len();
    let Some((ip, values)) = with_runtime(|rt| rt.deopt.take()) else {
        return 0.0;
    };
    let (locals, stack) = with_runtime(|rt| {
        let mut locals = Vec::new();
        let mut stack = Vec::new();
        for (i, (kind, v)) in values.into_iter().enumerate() {
            let value: Value<'static> = to_value(&rt.objects, &rt.values, kind, v);
            if i < num_locals {
                locals.push(value);
            } else {
                stack.push(value);
            }
        }
        (locals, stack)
    });
    let args: Vec<Value<'static>> = locals.iter().skip(1).take(num_params).copied().collect();
    tracing::debug!("su-jit: direct deopt at ip {}", ip);
    FORCED.with(|f| *f.borrow_mut() = Some((method, ip as usize, locals, stack)));
    DEOPTS.with(|d| d.set(d.get() + 1));
    let result = Value::Object(receiver).call_method_with_args(
        disp as usize,
        FunctionArgs::from_slice(&args),
        activation,
    );
    FORCED.with(|f| f.borrow_mut().take());
    match result {
        Ok(v) => match code {
            0 => match v {
                Value::Number(n) => n,
                Value::Integer(i) => i as f64,
                _ => {
                    with_runtime(|rt| rt.bad = true);
                    f64::NAN
                }
            },
            1 => v.coerce_to_boolean() as u8 as f64,
            _ => 0.0,
        },
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

struct Runtime {
    values: Vec<Value<'static>>,
    depth: u32,
    scope: Option<ScopeChain<'static>>,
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
            values: Vec::new(),
            depth: 0,
            scope: None,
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
    static FRAME_DIRECT: Cell<bool> = const { Cell::new(true) };
    static FILTER: RefCell<Option<String>> = const { RefCell::new(None) };
    static CONSTS: RefCell<Vec<Vec<Object<'static>>>> = const { RefCell::new(Vec::new()) };
    static CLASSES: RefCell<Vec<Class<'static>>> = const { RefCell::new(Vec::new()) };
    static STRINGS: RefCell<Vec<crate::string::AvmAtom<'static>>> = const { RefCell::new(Vec::new()) };
    static GENERIC: RefCell<Vec<Op<'static>>> = const { RefCell::new(Vec::new()) };
    static NATIVE_SITES: RefCell<Vec<Native>> = const { RefCell::new(Vec::new()) };
    static GLOBAL_CONSTS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static DIRECT: RefCell<Vec<DirectInfo>> = const { RefCell::new(Vec::new()) };
    static SITES: RefCell<Vec<Site>> = const { RefCell::new(Vec::new()) };
    static FORCED: RefCell<Option<Forced>> = const { RefCell::new(None) };
    static OBJ_CACHE: UnsafeCell<ObjCache> = const { UnsafeCell::new((0, Vec::new())) };
    static MULTINAMES: RefCell<Vec<Gc<'static, Multiname<'static>>>> = const { RefCell::new(Vec::new()) };
}

fn with_runtime<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RUNTIME.with(|rt| f(unsafe { &mut *rt.get() }))
}

const MAX_OBJECTS: usize = 1 << 20;

pub fn jit_layout_debug() -> String {
    LAYOUT.with(|l| format!("{l:?}"))
}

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
                remember(rt, entry);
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

pub fn helper_call(handle: f64, disp: u32, code: u32) -> f64 {
    let ret = code & 15;
    let receiver_kind = code >> 4;
    let prepared = with_runtime(|rt| {
        let raw = std::mem::take(&mut rt.call_args);
        let receiver = if receiver_kind == 5 {
            to_value(&rt.objects, &rt.values, 5, handle)
        } else {
            Value::Object(find_object(rt, handle)?)
        };
        let args: Vec<Value<'static>> = raw
            .iter()
            .map(|&(kind, v)| to_value(&rt.objects, &rt.values, kind, v))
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
    let result = receiver.null_check(activation, None).and_then(|receiver| {
        receiver.call_method_with_args(disp as usize, FunctionArgs::from_slice(&args), activation)
    });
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
                    remember(rt, entry);
                    entry.base
                }
                _ => -1.0,
            },
            4 => push_value(rt, v),
            _ => 0.0,
        },
    })
}

fn push_value(rt: &mut Runtime, v: Value<'_>) -> f64 {
    if rt.values.len() >= MAX_OBJECTS {
        return -2.0;
    }
    rt.values
        .push(unsafe { std::mem::transmute::<Value<'_>, Value<'static>>(v) });
    (rt.values.len() - 1) as f64
}

fn activation_ptr() -> Option<&'static mut Activation<'static, 'static>> {
    let ptr = with_runtime(|rt| rt.activation);
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *(ptr as *mut Activation<'static, 'static>) })
    }
}

fn value_of(kind: u32, v: f64) -> Value<'static> {
    with_runtime(|rt| to_value(&rt.objects, &rt.values, kind, v))
}

fn set_error(e: Error<'_>) {
    let e = unsafe { std::mem::transmute::<Error<'_>, Error<'static>>(e) };
    with_runtime(|rt| rt.error = Some(e));
}

fn store_result(kind: u32, v: Value<'_>) -> f64 {
    with_runtime(|rt| match kind {
        2 => match v {
            Value::Object(o) => {
                let entry = Entry::new(o);
                remember(rt, entry);
                entry.base
            }
            _ => -1.0,
        },
        _ => push_value(rt, v),
    })
}

pub fn helper_get_any(handle: f64, slot: u32) -> f64 {
    let Some(base) = base_of(handle) else {
        return -2.0;
    };
    let v = base.get_slot(slot as usize);
    with_runtime(|rt| push_value(rt, v))
}

pub fn helper_set_coerce(handle: f64, slot: u32, value: f64, kind: u32) {
    let receiver = with_runtime(|rt| find_object(rt, handle));
    let (Some(receiver), Some(activation)) = (receiver, activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return;
    };
    let value = value_of(kind, value);
    if let Err(e) = receiver.set_slot(slot as usize, value, activation) {
        set_error(e);
    }
}

pub fn helper_any_op(op: u32, idx: f64) -> f64 {
    let v = value_of(5, idx);
    if op == 0 {
        return v.coerce_to_boolean() as u8 as f64;
    }
    let Some(activation) = activation_ptr() else {
        with_runtime(|rt| rt.bad = true);
        return f64::NAN;
    };
    let r = match op {
        1 => v.coerce_to_number(activation),
        2 => v.coerce_to_i32(activation).map(|i| i as f64),
        _ => v.coerce_to_u32(activation).map(|i| i as f64),
    };
    r.unwrap_or_else(|e| {
        set_error(e);
        0.0
    })
}

pub fn helper_coerce(class_id: u32, idx: f64) -> f64 {
    let v = value_of(5, idx);
    let class = CLASSES.with(|c| c.borrow().get(class_id as usize).copied());
    let (Some(class), Some(activation)) = (class, activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return -1.0;
    };
    match v.coerce_to_type(activation, class) {
        Ok(v) => store_result(2, v),
        Err(e) => {
            set_error(e);
            -1.0
        }
    }
}

fn multiname(id: u32) -> Option<Gc<'static, Multiname<'static>>> {
    MULTINAMES.with(|m| m.borrow().get(id as usize).copied())
}

pub fn helper_call_prop(recv_kind: u32, recv: f64, mn: u32) -> f64 {
    let args: Vec<Value<'static>> = with_runtime(|rt| {
        std::mem::take(&mut rt.call_args)
            .iter()
            .map(|&(kind, v)| to_value(&rt.objects, &rt.values, kind, v))
            .collect()
    });
    let receiver = value_of(recv_kind, recv);
    let (Some(mn), Some(activation)) = (multiname(mn), activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return -2.0;
    };
    let r = receiver
        .null_check(activation, Some(&mn))
        .and_then(|r| r.call_property(&mn, FunctionArgs::from_slice(&args), activation));
    match r {
        Ok(v) => store_result(5, v),
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

pub fn helper_get_prop(recv_kind: u32, recv: f64, mn: u32) -> f64 {
    let receiver = value_of(recv_kind, recv);
    let (Some(mn), Some(activation)) = (multiname(mn), activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return -2.0;
    };
    let r = receiver
        .null_check(activation, Some(&mn))
        .and_then(|r| r.get_property(&mn, activation));
    match r {
        Ok(v) => store_result(5, v),
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

pub fn helper_set_prop(recv_kind: u32, recv: f64, mn: u32, value_kind: u32, value: f64) {
    let receiver = value_of(recv_kind, recv);
    let value = value_of(value_kind, value);
    let (Some(mn), Some(activation)) = (multiname(mn), activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return;
    };
    let r = receiver
        .null_check(activation, Some(&mn))
        .and_then(|r| r.set_property(&mn, value, activation));
    if let Err(e) = r {
        set_error(e);
    }
}

pub fn helper_equals(ka: u32, a: f64, kb: u32, b: f64, strict: u32) -> f64 {
    let a = value_of(ka, a);
    let b = value_of(kb, b);
    if strict != 0 {
        return a.strict_eq(&b) as u8 as f64;
    }
    let Some(activation) = activation_ptr() else {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    };
    match a.abstract_eq(&b, activation) {
        Ok(r) => r as u8 as f64,
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

pub fn helper_add(ka: u32, a: f64, kb: u32, b: f64, _unused: u32) -> f64 {
    let a = value_of(ka, a);
    let b = value_of(kb, b);
    let Some(activation) = activation_ptr() else {
        with_runtime(|rt| rt.bad = true);
        return -2.0;
    };
    match activation.add_values(a, b) {
        Ok(v) => with_runtime(|rt| push_value(rt, v)),
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

pub fn helper_push_string(id: u32) -> f64 {
    let Some(atom) = STRINGS.with(|s| s.borrow().get(id as usize).copied()) else {
        with_runtime(|rt| rt.bad = true);
        return -2.0;
    };
    with_runtime(|rt| push_value(rt, Value::from(atom)))
}

pub fn helper_exec(site: u32, result_kind: u32) -> f64 {
    let args: Vec<Value<'static>> = with_runtime(|rt| {
        std::mem::take(&mut rt.call_args)
            .iter()
            .map(|&(kind, v)| to_value(&rt.objects, &rt.values, kind, v))
            .collect()
    });
    let op = GENERIC.with(|g| g.borrow().get(site as usize).copied());
    let scope = with_runtime(|rt| rt.scope);
    let (Some(op), Some(scope), Some(activation)) = (op, scope, activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    };
    let pushes = result_kind != 3;
    match Activation::exec_detached_op(activation.context, scope, op, &args, pushes) {
        Ok(None) => 0.0,
        Ok(Some(v)) => match result_kind {
            0 => match v {
                Value::Number(n) => n,
                Value::Integer(i) => i as f64,
                _ => {
                    with_runtime(|rt| rt.bad = true);
                    f64::NAN
                }
            },
            1 => v.coerce_to_boolean() as u8 as f64,
            _ => with_runtime(|rt| push_value(rt, v)),
        },
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

fn generic_site(op: Op<'_>) -> u32 {
    let op = unsafe { std::mem::transmute::<Op<'_>, Op<'static>>(op) };
    GENERIC.with(|g| {
        let mut g = g.borrow_mut();
        g.push(op);
        (g.len() - 1) as u32
    })
}

fn lazy_count(mn: Gc<'_, Multiname<'_>>) -> usize {
    mn.has_lazy_name() as usize + mn.has_lazy_ns() as usize
}

fn generic_effect(op: &Op<'_>) -> Option<(usize, u32)> {
    Some(match op {
        Op::GetPropertyFast { multiname } | Op::GetPropertySlow { multiname } => {
            (1 + lazy_count(*multiname), 5)
        }
        Op::SetPropertyFast { multiname } | Op::SetPropertySlow { multiname } => {
            (2 + lazy_count(*multiname), 3)
        }
        Op::ConstructSlot { num_args, .. } | Op::Construct { num_args } => {
            (1 + *num_args as usize, 5)
        }
        Op::ConstructProp {
            multiname,
            num_args,
        } => (1 + *num_args as usize + lazy_count(*multiname), 5),
        Op::NewArray { num_args } => (*num_args as usize, 5),
        Op::DeleteProperty { multiname } => (1 + lazy_count(*multiname), 1),
        Op::NewObject { num_args } => (2 * *num_args as usize, 5),
        Op::ApplyType { num_types } => (1 + *num_types as usize, 5),
        Op::CoerceO | Op::CoerceS | Op::ConvertO | Op::ConvertS | Op::TypeOf => (1, 5),
        Op::AsType { .. } => (1, 5),
        Op::IsType { .. } => (1, 1),
        Op::AsTypeLate | Op::NextName | Op::NextValue => (2, 5),
        Op::IsTypeLate | Op::InstanceOf | Op::In => (2, 1),
        Op::Modulo | Op::Subtract { .. } | Op::Multiply | Op::Divide => (2, 0),
        Op::HasNext => (2, 0),
        Op::Negate | Op::Increment | Op::Decrement => (1, 0),
        Op::LessThan | Op::LessEquals | Op::GreaterThan | Op::GreaterEquals => (2, 1),
        _ => return None,
    })
}

fn native_site(f: Native) -> u32 {
    NATIVE_SITES.with(|n| {
        let mut n = n.borrow_mut();
        match n.iter().position(|x| std::ptr::fn_addr_eq(*x, f)) {
            Some(i) => i as u32,
            None => {
                n.push(f);
                (n.len() - 1) as u32
            }
        }
    })
}

pub fn helper_native_any(site: u32, push: u32) -> f64 {
    let mut args: Vec<Value<'static>> = with_runtime(|rt| {
        std::mem::take(&mut rt.call_args)
            .iter()
            .map(|&(kind, v)| to_value(&rt.objects, &rt.values, kind, v))
            .collect()
    });
    let f = NATIVE_SITES.with(|n| n.borrow().get(site as usize).copied());
    let (Some(f), Some(activation)) = (f, activation_ptr()) else {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    };
    if args.is_empty() {
        with_runtime(|rt| rt.bad = true);
        return 0.0;
    }
    let receiver = args.remove(0);
    let receiver = match receiver.null_check(activation, None) {
        Ok(r) => r,
        Err(e) => {
            set_error(e);
            return 0.0;
        }
    };
    match f(activation, receiver, FunctionArgs::from_slice(&args)) {
        Ok(v) if push != 0 => with_runtime(|rt| push_value(rt, v)),
        Ok(_) => 0.0,
        Err(e) => {
            set_error(e);
            0.0
        }
    }
}

pub fn helper_outer(index: u32, expected: f64) -> f64 {
    let scope = with_runtime(|rt| rt.scope);
    let Some(scope) = scope else {
        return -2.0;
    };
    let Some(s) = scope.get(index as usize) else {
        return -2.0;
    };
    let Value::Object(o) = s.values() else {
        return -2.0;
    };
    let base = Gc::as_ptr(o.gc_base()) as usize as f64;
    if base == expected { base } else { -2.0 }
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

fn to_value<'gc>(objects: &[Entry], values: &[Value<'static>], kind: u32, v: f64) -> Value<'gc> {
    if kind == 5 {
        return values
            .get(v as usize)
            .map(|x| unsafe { std::mem::transmute::<Value<'static>, Value<'gc>>(*x) })
            .unwrap_or(Value::Undefined);
    }
    match kind {
        0 => Value::Number(v),
        1 => Value::Bool(v != 0.0),
        2 => {
            if v < 0.0 {
                Value::Null
            } else {
                cached(v)
                    .or_else(|| objects.iter().rev().find(|e| e.base == v).map(|e| e.object))
                    .or_else(|| global_const(v))
                    .map(|o| Value::Object(unerase(o)))
                    .unwrap_or(Value::Null)
            }
        }
        _ => Value::Undefined,
    }
}

pub fn try_exec<'gc>(
    method: Method<'gc>,
    scope: ScopeChain<'gc>,
    receiver: Value<'gc>,
    arguments: FunctionArgs<'_, 'gc>,
    bound_superclass: Option<crate::avm2::ClassObject<'gc>>,
    callee: Option<crate::avm2::object::FunctionObject<'gc>>,
    activation: &mut Activation<'_, 'gc>,
) -> Result<JitOutcome<'gc>, Error<'gc>> {
    let forced = FORCED.with(|f| {
        let mut f = f.borrow_mut();
        let erased = unsafe { std::mem::transmute::<Method<'gc>, Method<'static>>(method) };
        if f.as_ref().is_some_and(|(m, ..)| *m == erased) {
            f.take()
        } else {
            None
        }
    });
    if let Some((_, ip, locals, stack)) = forced {
        let cast = |v: Vec<Value<'static>>| -> Vec<Value<'gc>> {
            v.into_iter()
                .map(|x| unsafe { std::mem::transmute::<Value<'static>, Value<'gc>>(x) })
                .collect()
        };
        return Ok(JitOutcome::Resume {
            ip,
            locals: cast(locals),
            stack: cast(stack),
        });
    }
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
                compile(method, scope, activation)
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
    if with_runtime(|rt| rt.depth == 0) {
        new_generation();
    }
    let this_entry = Entry::new(this);
    objects.push(this_entry);
    cache_only(this_entry);
    let mut args = [0.0f64; 9];
    let mut pending: Vec<(usize, Value<'gc>)> = Vec::new();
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
                    pending.push((i + 1, arg));
                    continue;
                };
                if class == activation.avm2().class_defs().object {
                    let v = if matches!(arg, Value::Undefined) {
                        Value::Null
                    } else {
                        arg
                    };
                    pending.push((i + 1, v));
                    continue;
                }
                match arg {
                    Value::Null => *slot = -1.0,
                    Value::Object(o) if arg.is_of_type(class) => {
                        let entry = Entry::new(o);
                        objects.push(entry);
                        cache_only(entry);
                        *slot = entry.base;
                    }
                    _ => return Ok(JitOutcome::NotHandled),
                }
            }
        }
    }

    let mc: *const Mutation<'gc> = activation.gc();
    let scope_static =
        unsafe { std::mem::transmute::<ScopeChain<'gc>, ScopeChain<'static>>(scope) };
    let backend = BACKEND.with(|b| {
        b.borrow()
            .as_ref()
            .map(|b| b.as_ref() as *const dyn JitBackend)
    });
    let mut run = |act_ptr: *mut (), objects: Vec<Entry>, args: &mut [f64; 9]| {
        let previous = with_runtime(|rt| {
            if rt.depth == 0 {
                rt.values.clear();
            }
            rt.depth += 1;
            for (i, v) in pending.drain(..) {
                args[i] = rt.values.len() as f64;
                rt.values
                    .push(unsafe { std::mem::transmute::<Value<'gc>, Value<'static>>(v) });
            }
            (
                rt.scope.replace(scope_static),
                std::mem::replace(&mut rt.objects, objects),
                std::mem::replace(&mut rt.mc, mc.cast::<Mutation<'static>>()),
                std::mem::replace(&mut rt.activation, act_ptr),
                rt.deopt.take(),
                std::mem::take(&mut rt.bad),
                rt.error.take(),
                std::mem::take(&mut rt.call_args),
            )
        });
        let result = backend
            .and_then(|backend| unsafe { &*backend }.call(handle, &args[..params.len() + 1]));
        (result, previous)
    };
    let (result, previous) = if makes_calls {
        let stack = activation.context.avm2.stack;
        let frame = stack.get_frame_for_method(method);
        let caller_dxns = activation.default_xml_namespace();
        let mut own = Activation::from_nothing(activation.context);
        if own
            .init_from_method(
                method,
                scope,
                receiver,
                arguments,
                frame,
                bound_superclass,
                callee,
                caller_dxns,
            )
            .is_err()
        {
            own.cleanup();
            return Ok(JitOutcome::NotHandled);
        }
        own.context.avm2.push_call(own.gc(), method);
        let ptr = &mut own as *mut Activation<'_, 'gc> as *mut ();
        let out = run(ptr, objects, &mut args);
        own.context.avm2.pop_call(own.gc());
        own.cleanup();
        out
    } else {
        let ptr = activation as *mut Activation<'_, 'gc> as *mut ();
        run(ptr, objects, &mut args)
    };
    let (objects, deopt, bad, error) = with_runtime(|rt| {
        rt.scope = previous.0;
        rt.depth -= 1;
        let objects = std::mem::replace(&mut rt.objects, previous.1);
        rt.mc = previous.2;
        rt.activation = previous.3;
        let deopt = std::mem::replace(&mut rt.deopt, previous.4);
        let bad = std::mem::replace(&mut rt.bad, previous.5);
        let error = std::mem::replace(&mut rt.error, previous.6);
        rt.call_args = previous.7;
        (objects, deopt, bad, error)
    });
    let finish = |objects: Vec<Entry>| {
        with_runtime(|rt| {
            rt.spare = objects;
            if rt.depth == 0 {
                rt.values.clear();
            }
        })
    };
    if bad {
        tracing::debug!("su-jit: bad result, disabling {}", method_name(method));
        method.set_jit_state(JitState::Failed);
    }
    if let Some(error) = error {
        finish(objects);
        let error = unsafe { std::mem::transmute::<Error<'static>, Error<'gc>>(error) };
        return Err(error);
    }
    let Some(result) = result else {
        finish(objects);
        tracing::debug!("su-jit: call failed, disabling {}", method_name(method));
        method.set_jit_state(JitState::Failed);
        return Ok(JitOutcome::NotHandled);
    };

    if let Some((ip, values)) = deopt {
        DEOPTS.with(|d| d.set(d.get() + 1));
        tracing::debug!("su-jit: deopt at ip {}", ip);
        let num_locals = method.body().map(|b| b.num_locals as usize).unwrap_or(0);
        let mut locals = Vec::with_capacity(num_locals);
        let mut stack = Vec::new();
        with_runtime(|rt| {
            for (i, (kind, v)) in values.into_iter().enumerate() {
                let value = to_value(&objects, &rt.values, kind, v);
                if i < num_locals {
                    locals.push(value);
                } else {
                    stack.push(value);
                }
            }
        });
        finish(objects);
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
        RetKind::Obj => with_runtime(|rt| to_value(&objects, &rt.values, 2, result)),
        RetKind::Any => with_runtime(|rt| to_value(&objects, &rt.values, 5, result)),
    };
    finish(objects);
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
    Any,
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
            Ty::Any => Some(5),
            Ty::Mixed => None,
        }
    }
}

fn join<'gc>(a: Ty<'gc>, b: Ty<'gc>) -> Ty<'gc> {
    match (a, b) {
        _ if a == b => a,
        (Ty::Obj(c), Ty::Null) | (Ty::Null, Ty::Obj(c)) => Ty::Obj(c),
        (Ty::Obj(x), Ty::Obj(y)) => {
            let mut c = Some(x);
            while let Some(k) = c {
                if y.has_class_in_chain(k) {
                    return if k.super_class().is_some() {
                        Ty::Obj(k)
                    } else {
                        Ty::Mixed
                    };
                }
                c = k.super_class();
            }
            Ty::Mixed
        }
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
    Any,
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
    generic: Vec<bool>,
    consts: Vec<Object<'gc>>,
    frame: bool,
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
    let Some(slot_class) = pc.get_class(activation).ok()? else {
        return Some(SlotKind::Any);
    };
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
        Some(SlotKind::Any)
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
            .map(|&(kind, v)| to_value(&rt.objects, &rt.values, kind, v))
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
        SlotKind::Any => Ty::Any,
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
        SlotKind::Any => false,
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

fn class_id(class: Class<'_>) -> u32 {
    let class = unsafe { std::mem::transmute::<Class<'_>, Class<'static>>(class) };
    CLASSES.with(|c| {
        let mut c = c.borrow_mut();
        match c.iter().position(|x| *x == class) {
            Some(i) => i as u32,
            None => {
                c.push(class);
                (c.len() - 1) as u32
            }
        }
    })
}

fn string_id(atom: crate::string::AvmAtom<'_>) -> u32 {
    let atom = unsafe {
        std::mem::transmute::<crate::string::AvmAtom<'_>, crate::string::AvmAtom<'static>>(atom)
    };
    STRINGS.with(|m| {
        let mut m = m.borrow_mut();
        match m.iter().position(|x| *x == atom) {
            Some(i) => i as u32,
            None => {
                m.push(atom);
                (m.len() - 1) as u32
            }
        }
    })
}

fn multiname_id(mn: Gc<'_, Multiname<'_>>) -> u32 {
    let mn = unsafe {
        std::mem::transmute::<Gc<'_, Multiname<'_>>, Gc<'static, Multiname<'static>>>(mn)
    };
    MULTINAMES.with(|m| {
        let mut m = m.borrow_mut();
        match m.iter().position(|x| Gc::ptr_eq(*x, mn)) {
            Some(i) => i as u32,
            None => {
                m.push(mn);
                (m.len() - 1) as u32
            }
        }
    })
}

fn analyze<'gc>(
    activation: &mut Activation<'_, 'gc>,
    scope: Option<ScopeChain<'gc>>,
    ops: &[Op<'gc>],
    init: Vec<Ty<'gc>>,
) -> Result<Analysis<'gc>, String> {
    let n = ops.len();
    let num_locals = init.len();
    let mut entry: Vec<Option<St<'gc>>> = vec![None; n];
    let mut slots: Vec<Option<SlotKind<'gc>>> = vec![None; n];
    let mut calls: Vec<Option<u32>> = vec![None; n];
    let mut generic: Vec<bool> = vec![false; n];
    let mut consts: Vec<Object<'gc>> = Vec::new();
    let mut frame = false;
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
        let top_numeric = |n: usize| {
            st.stack.len() >= n && st.stack[st.stack.len() - n..].iter().all(|t| t.numeric())
        };
        let generic_now = match op {
            Op::Modulo => true,
            Op::Subtract { .. }
            | Op::Multiply
            | Op::Divide
            | Op::LessThan
            | Op::LessEquals
            | Op::GreaterThan
            | Op::GreaterEquals => !top_numeric(2),
            Op::Negate | Op::Increment | Op::Decrement => !top_numeric(1),
            _ => false,
        };
        macro_rules! generic_op {
            () => {{
                let (pops, rk) = generic_effect(op).ok_or_else(|| fail(ip, op, "unsupported"))?;
                need!(st.stack.len() >= pops, "underflow");
                for _ in 0..pops {
                    let t = pop!();
                    need!(t.kind().is_some(), "generic operand");
                }
                calls[ip] = Some(generic_site(*op));
                generic[ip] = true;
                frame = true;
                match rk {
                    0 => st.stack.push(Ty::Num),
                    1 => st.stack.push(Ty::Bool),
                    5 => st.stack.push(Ty::Any),
                    _ => {}
                }
            }};
        }
        match op {
            _ if generic_now => generic_op!(),
            Op::PushDouble { .. } | Op::PushInt { .. } | Op::PushUint { .. } => {
                st.stack.push(Ty::Num)
            }
            Op::PushTrue | Op::PushFalse => st.stack.push(Ty::Bool),
            Op::PushString { string } => {
                calls[ip] = Some(string_id(*string));
                st.stack.push(Ty::Any);
            }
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
                    need!(v.kind().is_some(), "slot write type");
                    k = SlotKind::Any;
                    frame = true;
                }
                slots[ip] = Some(k);
            }
            Op::CallMethod {
                index,
                num_args,
                push_return_value,
            } => {
                for _ in 0..*num_args {
                    let t = pop!();
                    need!(t.kind().is_some(), "arg type");
                }
                let r = pop!();
                let vtable = match r {
                    Ty::Obj(class) => Some(class.vtable()),
                    Ty::Const(i) => Some(consts[i as usize].vtable()),
                    Ty::Any => None,
                    _ => return Err(fail(ip, op, "call receiver")),
                };
                let (ret_ty, code) = match vtable {
                    None => {
                        frame = true;
                        (Ty::Any, 4 | (5 << 4))
                    }
                    Some(vtable) => {
                        let callee = vtable
                            .get_method(*index)
                            .ok_or_else(|| fail(ip, op, "no method"))?;
                        callee
                            .resolve_info(activation)
                            .map_err(|_| fail(ip, op, "resolve"))?;
                        match callee.resolved_return_type() {
                            Some(c) if c.is_builtin_void() => (Ty::Undef, 3),
                            Some(c) => match num_kind(activation, Some(c)) {
                                Some(_) => (Ty::Num, 0),
                                None if c == activation.avm2().class_defs().boolean => {
                                    (Ty::Bool, 1)
                                }
                                None if is_object_class(activation, c) => (Ty::Obj(c), 2),
                                None => (Ty::Any, 4),
                            },
                            None => (Ty::Any, 4),
                        }
                    }
                };
                calls[ip] = Some(code);
                if *push_return_value {
                    st.stack.push(ret_ty);
                }
            }
            Op::CallProperty {
                multiname,
                num_args,
            }
            | Op::CallPropVoid {
                multiname,
                num_args,
            } => {
                need!(!multiname.has_lazy_component(), "lazy name");
                for _ in 0..*num_args {
                    let t = pop!();
                    need!(t.kind().is_some(), "arg type");
                }
                let r = pop!();
                need!(r.kind().is_some() && r != Ty::Undef, "receiver type");
                calls[ip] = Some(multiname_id(*multiname));
                frame = true;
                if matches!(op, Op::CallProperty { .. }) {
                    st.stack.push(Ty::Any);
                }
            }
            Op::GetPropertyStatic { multiname } => {
                need!(!multiname.has_lazy_component(), "lazy name");
                let r = pop!();
                need!(r.kind().is_some() && r != Ty::Undef, "receiver type");
                calls[ip] = Some(multiname_id(*multiname));
                frame = true;
                st.stack.push(Ty::Any);
            }
            Op::SetPropertyStatic { multiname } => {
                need!(!multiname.has_lazy_component(), "lazy name");
                let v = pop!();
                let r = pop!();
                need!(v.kind().is_some(), "value type");
                need!(r.kind().is_some() && r != Ty::Undef, "receiver type");
                calls[ip] = Some(multiname_id(*multiname));
                frame = true;
            }
            Op::GetOuterScope { index } => {
                let object = scope
                    .and_then(|s| s.get(*index))
                    .and_then(|s| s.values().as_object())
                    .ok_or_else(|| fail(ip, op, "outer scope"))?;
                let i = match consts.iter().position(|c| Object::ptr_eq(*c, object)) {
                    Some(i) => i,
                    None => {
                        consts.push(object);
                        consts.len() - 1
                    }
                };
                calls[ip] = Some(i as u32);
                st.stack.push(Ty::Const(i as u16));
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
                let n = *num_args as usize;
                need!(st.stack.len() > n, "underflow");
                let known = native_id(*method)
                    .filter(|_| st.stack[st.stack.len() - n..].iter().all(|t| t.numeric()));
                for _ in 0..n {
                    let t = pop!();
                    need!(t.kind().is_some(), "native arg");
                }
                let r = pop!();
                need!(r.kind().is_some(), "native receiver");
                let ret = match known {
                    Some(id) => {
                        calls[ip] = Some(id);
                        Ty::Num
                    }
                    None => {
                        calls[ip] = Some(GENERIC_NATIVE | native_site(*method));
                        frame = true;
                        Ty::Any
                    }
                };
                if *push_return_value {
                    st.stack.push(ret);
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
                if t == Ty::Any {
                    need!(is_object_class(activation, *class), "coerce any");
                    calls[ip] = Some(class_id(*class));
                    frame = true;
                    st.stack.push(Ty::Obj(*class));
                } else {
                    let ok = match t {
                        Ty::Null => is_object_class(activation, *class),
                        Ty::Obj(c) => c.has_class_in_chain(*class),
                        _ => false,
                    };
                    need!(ok, "coerce");
                    st.stack.push(t);
                }
            }
            Op::Equals | Op::StrictEquals => {
                let b = pop!();
                let a = pop!();
                let objects_ok = a.objectish()
                    && b.objectish()
                    && identity_comparable(activation, a)
                    && identity_comparable(activation, b);
                let any_ok =
                    (a == Ty::Any || b == Ty::Any) && a.kind().is_some() && b.kind().is_some();
                if any_ok && matches!(op, Op::Equals) {
                    frame = true;
                }
                need!(
                    (a == Ty::Num && b == Ty::Num) || objects_ok || any_ok,
                    "equals type"
                );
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
                need!(t.numeric() || t.objectish() || t == Ty::Any, "not type");
                st.stack.push(Ty::Bool);
            }
            Op::IfTrue { offset } | Op::IfFalse { offset } => {
                let t = pop!();
                need!(t.numeric() || t.objectish() || t == Ty::Any, "branch type");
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
                    Ty::Any => RetKind::Any,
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
            Op::CoerceSwapPop { class } => {
                let t = pop!();
                pop!();
                if t == Ty::Any {
                    need!(is_object_class(activation, *class), "coerce any");
                    calls[ip] = Some(class_id(*class));
                    frame = true;
                    st.stack.push(Ty::Obj(*class));
                } else {
                    let ok = match t {
                        Ty::Null => is_object_class(activation, *class),
                        Ty::Obj(c) => c.has_class_in_chain(*class),
                        _ => false,
                    };
                    need!(ok, "coerce");
                    st.stack.push(t);
                }
            }
            Op::CoerceD | Op::CoerceI | Op::CoerceU => {
                let t = pop!();
                if t == Ty::Any {
                    frame = true;
                } else {
                    need!(t.numeric(), "coerce num");
                }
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
                if matches!(op, Op::Add { .. })
                    && !(a.numeric() && b.numeric())
                    && a.kind().is_some()
                    && b.kind().is_some()
                {
                    frame = true;
                    st.stack.push(Ty::Any);
                } else {
                    need!(a.numeric() && b.numeric(), "arith type");
                    st.stack.push(Ty::Num);
                }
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
            Op::CoerceB => {
                let t = pop!();
                need!(
                    t.numeric() || t.objectish() || t == Ty::Any,
                    "coerce b type"
                );
                st.stack.push(Ty::Bool);
            }
            _ => generic_op!(),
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
        generic,
        consts,
        frame,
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
const F_GET_ANY: u32 = 9;
const F_SET_COERCE: u32 = 10;
const F_ANY_OP: u32 = 11;
const F_COERCE: u32 = 12;
const F_CALL_PROP: u32 = 13;
const F_GET_PROP: u32 = 14;
const F_SET_PROP: u32 = 15;
const F_EQUALS: u32 = 16;
const F_OUTER: u32 = 17;
const F_ADD: u32 = 18;
const F_PUSH_STRING: u32 = 19;
const F_EXEC: u32 = 20;
const F_NATIVE_ANY: u32 = 21;
const F_RESOLVE: u32 = 22;
const F_PENDING: u32 = 23;
const F_FINISH: u32 = 24;
const F_PUSH_FRAME: u32 = 25;
const F_POP_FRAME: u32 = 26;
const F_TOI32: u32 = 27;
const FIXED_TYPES: u32 = 15;
const GENERIC_NATIVE: u32 = 0x4000_0000;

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

fn emit_inline_bool_load(c: &mut Code, m: &MemLayout, recv: u32, slot: u32, addr: u32) {
    let base = slot * m.value_size;
    emit_slots_addr(c, m, recv, addr);
    for (i, &(off, tag)) in m.bool_tags.iter().enumerate() {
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
    c.op(0x04).op(F64);
    c.get(addr).op(0x2d).u32(0).u32(base + m.bool_off).op(0xb8);
    c.op(0x05);
    c.get(recv).i32c(slot as i32).op(0x10).u32(F_GET_NUM);
    c.op(0x0b);
}

fn emit_inline_bool_store(
    c: &mut Code,
    m: &MemLayout,
    recv: u32,
    slot: u32,
    addr: u32,
    value: u32,
    from_bool: bool,
) {
    let base = slot * m.value_size;
    emit_slots_addr(c, m, recv, addr);
    c.get(addr);
    if from_bool {
        c.get(value).f64c(0.0).op(0x62);
    } else {
        c.truthy(value);
    }
    c.op(0x3a).u32(0).u32(base + m.bool_off);
    for &(off, tag) in &m.bool_tags {
        c.get(addr).i32c(tag as i32).op(0x3a).u32(0).u32(base + off);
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

fn emit_status(c: &mut Code) {
    c.op(0x10).u32(F_STATUS).op(0x04).op(0x40);
    c.f64c(0.0).op(0x0f);
    c.op(0x0b);
}

fn emit_truthy(c: &mut Code, local: u32, ty: Ty<'_>) -> Option<()> {
    if ty == Ty::Any {
        c.i32c(0)
            .get(local)
            .op(0x10)
            .u32(F_ANY_OP)
            .f64c(0.0)
            .op(0x62);
    } else if ty.objectish() {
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
        | Op::PushNull
        | Op::PushString { .. }
        | Op::GetOuterScope { .. }
        | Op::GetScriptGlobals { .. } => (0, 1),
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
    movie: usize,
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
    let addr2 = budget + 2;
    let temp_base = budget + 3;
    let direct_calls = mem.is_some()
        && BACKEND.with(|b| {
            b.borrow()
                .as_ref()
                .is_some_and(|b| b.supports_direct_calls())
        });
    let mut direct_sites = 0u32;
    let mut call_types: Vec<u32> = Vec::new();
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
            if an.generic[ip] {
                let site = an.calls[ip]?;
                let (pops, rk) = generic_effect(op)?;
                let base = d - pops;
                for k in 0..pops {
                    let t = st.stack[base + k];
                    c.i32c(t.kind()? as i32)
                        .get(slot(base + k))
                        .op(0x10)
                        .u32(F_ARG);
                }
                c.i32c(site as i32).i32c(rk as i32).op(0x10).u32(F_EXEC);
                if rk != 3 {
                    c.set(slot(base));
                } else {
                    c.op(0x1a);
                }
                emit_status(&mut c);
                vc.loads.clear();
                vc.pop(pops);
                if rk != 3 {
                    vc.push_fresh(1);
                }
                continue;
            }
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
                Op::PushString { .. } => {
                    let id = an.calls[ip]?;
                    c.i32c(id as i32).op(0x10).u32(F_PUSH_STRING).set(slot(d));
                    emit_sentinel_check(&mut c, &l, ip, st, slot(d))?;
                }
                Op::Add { .. } if !(st.stack[d - 1].numeric() && st.stack[d - 2].numeric()) => {
                    c.i32c(st.stack[d - 2].kind()? as i32)
                        .get(slot(d - 2))
                        .i32c(st.stack[d - 1].kind()? as i32)
                        .get(slot(d - 1))
                        .i32c(0)
                        .op(0x10)
                        .u32(F_ADD)
                        .set(slot(d - 2));
                    emit_status(&mut c);
                }
                Op::Pop
                | Op::Nop
                | Op::Debug { .. }
                | Op::DebugLine { .. }
                | Op::DebugFile { .. } => {}
                Op::Coerce { .. } => {
                    if st.stack[d - 1] == Ty::Any {
                        let id = an.calls[ip]?;
                        c.i32c(id as i32)
                            .get(slot(d - 1))
                            .op(0x10)
                            .u32(F_COERCE)
                            .set(slot(d - 1));
                        emit_status(&mut c);
                    }
                }
                Op::CoerceD | Op::CoerceI | Op::CoerceU if st.stack[d - 1] == Ty::Any => {
                    let code = match op {
                        Op::CoerceD => 1,
                        Op::CoerceI => 2,
                        _ => 3,
                    };
                    c.i32c(code)
                        .get(slot(d - 1))
                        .op(0x10)
                        .u32(F_ANY_OP)
                        .set(slot(d - 1));
                    emit_status(&mut c);
                }
                Op::CoerceD => {}
                Op::CoerceSwapPop { .. } => {
                    if st.stack[d - 1] == Ty::Any {
                        let id = an.calls[ip]?;
                        c.i32c(id as i32)
                            .get(slot(d - 1))
                            .op(0x10)
                            .u32(F_COERCE)
                            .set(slot(d - 2));
                        emit_status(&mut c);
                    } else {
                        c.get(slot(d - 1)).set(slot(d - 2));
                    }
                    let v = *vc.stack.last()?;
                    vc.pop(2);
                    vc.stack.push(v);
                    continue;
                }
                Op::CoerceB => {
                    emit_truthy(&mut c, slot(d - 1), st.stack[d - 1])?;
                    c.op(0xb8).set(slot(d - 1));
                }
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
                    let f = match k {
                        SlotKind::Obj(_) => F_GET_OBJ,
                        SlotKind::Any => F_GET_ANY,
                        _ => F_GET_NUM,
                    };
                    let t = vc.temp();
                    match mem {
                        Some(m) if k == SlotKind::Bool => {
                            emit_inline_bool_load(&mut c, m, recv_local, s, addr);
                            c.set(temp_base + t);
                        }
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
                    if f == F_GET_OBJ || f == F_GET_ANY {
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
                        && k == SlotKind::Bool
                    {
                        emit_inline_bool_store(
                            &mut c,
                            m,
                            slot(d - 2),
                            *index as u32,
                            addr,
                            slot(d - 1),
                            vt == Ty::Bool,
                        );
                        let s = *index as u32;
                        vc.loads.retain(|e| e.1 != s);
                        vc.pop(2);
                        continue;
                    }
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
                    if k == SlotKind::Any {
                        c.get(slot(d - 2))
                            .i32c(*index as i32)
                            .get(slot(d - 1))
                            .i32c(vt.kind()? as i32)
                            .op(0x10)
                            .u32(F_SET_COERCE);
                        emit_status(&mut c);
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
                        SlotKind::Any => return None,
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
                    if st.stack[recv] != Ty::Any && !vc.checked.contains(&recv_vn) {
                        emit_null_check(&mut c, &l, ip, st, slot(recv), st.stack[recv])?;
                        vc.checked.push(recv_vn);
                    }
                    let direct = match mem {
                        Some(m)
                            if direct_calls
                                && matches!(st.stack[recv], Ty::Obj(_))
                                && matches!(code, 0 | 1 | 3)
                                && st.stack[recv + 1..].iter().all(|t| {
                                    matches!(
                                        t,
                                        Ty::Num | Ty::Bool | Ty::Obj(_) | Ty::Null | Ty::Any
                                    )
                                }) =>
                        {
                            Some(m)
                        }
                        _ => None,
                    };
                    let mut close_direct = false;
                    if let Some(m) = direct {
                        let site = SITES.with(|sites| {
                            let mut sites = sites.borrow_mut();
                            sites.push(Site {
                                args: st.stack[recv + 1..]
                                    .iter()
                                    .map(|t| unsafe {
                                        std::mem::transmute::<Ty<'_>, Ty<'static>>(*t)
                                    })
                                    .collect(),
                                code,
                                movie,
                            });
                            (sites.len() - 1) as i32
                        });
                        let g_vt = 2 * direct_sites;
                        let g_idx = g_vt + 1;
                        direct_sites += 1;
                        if !call_types.contains(&(n as u32)) {
                            call_types.push(n as u32);
                        }
                        let type_index =
                            FIXED_TYPES + call_types.iter().position(|&x| x == n as u32)? as u32;
                        let t = vc.temp();
                        c.get(slot(recv))
                            .op(0xab)
                            .op(0x28)
                            .u32(0)
                            .u32(m.vtable_off)
                            .set(addr);
                        c.get(addr).op(0x23).u32(g_vt).op(0x47).op(0x04).op(0x40);
                        c.get(slot(recv))
                            .i32c(*index as i32)
                            .i32c(site)
                            .op(0x10)
                            .u32(F_RESOLVE)
                            .op(0x22)
                            .u32(addr2)
                            .op(0x24)
                            .u32(g_idx);
                        c.get(addr2).i32c(-2).op(0x47).op(0x04).op(0x40);
                        c.get(addr).op(0x24).u32(g_vt);
                        c.op(0x0b);
                        c.op(0x0b);
                        c.op(0x23).u32(g_idx).i32c(0).op(0x4e).op(0x04).op(0x40);
                        c.op(0x23).u32(g_idx).i32c(30).op(0x76).set(addr2);
                        c.get(addr2).op(0x04).op(0x40);
                        c.get(slot(recv))
                            .i32c(*index as i32)
                            .op(0x10)
                            .u32(F_PUSH_FRAME)
                            .op(0x1a);
                        c.op(0x0b);
                        c.get(slot(recv));
                        for k in 0..n {
                            c.get(slot(recv + 1 + k));
                        }
                        c.op(0x23)
                            .u32(g_idx)
                            .i32c(0x3fff_ffff)
                            .op(0x71)
                            .op(0x11)
                            .u32(type_index)
                            .u32(0);
                        c.set(temp_base + t);
                        c.get(addr2).op(0x04).op(0x40);
                        c.op(0x10).u32(F_POP_FRAME).op(0x1a);
                        emit_status(&mut c);
                        c.op(0x0b);
                        c.op(0x10).u32(F_PENDING).op(0x04).op(0x40);
                        c.get(slot(recv))
                            .i32c(*index as i32)
                            .i32c(site)
                            .op(0x10)
                            .u32(F_FINISH)
                            .set(temp_base + t);
                        emit_status(&mut c);
                        c.op(0x0b);
                        if *push_return_value {
                            c.get(temp_base + t).set(slot(recv));
                        }
                        c.op(0x05);
                        close_direct = true;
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
                    if close_direct {
                        c.op(0x0b);
                    }
                    vc.loads.clear();
                    vc.pop(n + 1);
                    if *push_return_value {
                        vc.push_fresh(1);
                    }
                    continue;
                }
                Op::CallProperty { num_args, .. } | Op::CallPropVoid { num_args, .. } => {
                    let mn = an.calls[ip]?;
                    let n = *num_args as usize;
                    let recv = d - 1 - n;
                    for k in 0..n {
                        let t = st.stack[recv + 1 + k];
                        c.i32c(t.kind()? as i32)
                            .get(slot(recv + 1 + k))
                            .op(0x10)
                            .u32(F_ARG);
                    }
                    c.i32c(st.stack[recv].kind()? as i32)
                        .get(slot(recv))
                        .i32c(mn as i32)
                        .op(0x10)
                        .u32(F_CALL_PROP);
                    let push = matches!(op, Op::CallProperty { .. });
                    if push {
                        c.set(slot(recv));
                    } else {
                        c.op(0x1a);
                    }
                    emit_status(&mut c);
                    vc.loads.clear();
                    vc.pop(n + 1);
                    if push {
                        vc.push_fresh(1);
                    }
                    continue;
                }
                Op::GetPropertyStatic { .. } => {
                    let mn = an.calls[ip]?;
                    c.i32c(st.stack[d - 1].kind()? as i32)
                        .get(slot(d - 1))
                        .i32c(mn as i32)
                        .op(0x10)
                        .u32(F_GET_PROP)
                        .set(slot(d - 1));
                    emit_status(&mut c);
                    vc.loads.clear();
                    vc.pop(1);
                    vc.push_fresh(1);
                    continue;
                }
                Op::SetPropertyStatic { .. } => {
                    let mn = an.calls[ip]?;
                    c.i32c(st.stack[d - 2].kind()? as i32)
                        .get(slot(d - 2))
                        .i32c(mn as i32)
                        .i32c(st.stack[d - 1].kind()? as i32)
                        .get(slot(d - 1))
                        .op(0x10)
                        .u32(F_SET_PROP);
                    emit_status(&mut c);
                    vc.loads.clear();
                    vc.pop(2);
                    continue;
                }
                Op::GetOuterScope { index } => {
                    let i = an.calls[ip]?;
                    let base = Gc::as_ptr(an.consts.get(i as usize)?.gc_base()) as usize as f64;
                    c.i32c(*index as i32)
                        .f64c(base)
                        .op(0x10)
                        .u32(F_OUTER)
                        .set(slot(d));
                    emit_sentinel_check(&mut c, &l, ip, st, slot(d))?;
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
                    if id & GENERIC_NATIVE != 0 {
                        for k in 0..=n {
                            let t = st.stack[recv + k];
                            c.i32c(t.kind()? as i32)
                                .get(slot(recv + k))
                                .op(0x10)
                                .u32(F_ARG);
                        }
                        c.i32c((id & !GENERIC_NATIVE) as i32)
                            .i32c(*push_return_value as i32)
                            .op(0x10)
                            .u32(F_NATIVE_ANY);
                        if *push_return_value {
                            c.set(slot(recv));
                        } else {
                            c.op(0x1a);
                        }
                        emit_status(&mut c);
                        vc.loads.clear();
                        vc.pop(n + 1);
                        if *push_return_value {
                            vc.push_fresh(1);
                        }
                        continue;
                    }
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
                Op::Equals | Op::StrictEquals
                    if st.stack[d - 1] == Ty::Any || st.stack[d - 2] == Ty::Any =>
                {
                    let strict = matches!(op, Op::StrictEquals);
                    c.i32c(st.stack[d - 2].kind()? as i32)
                        .get(slot(d - 2))
                        .i32c(st.stack[d - 1].kind()? as i32)
                        .get(slot(d - 1))
                        .i32c(strict as i32)
                        .op(0x10)
                        .u32(F_EQUALS)
                        .set(slot(d - 2));
                    if !strict {
                        emit_status(&mut c);
                    }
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
    body.u32(4).op(I32);
    if vc.max_temp > 0 {
        body.u32(vc.max_temp).op(F64);
    }
    body.bytes.extend_from_slice(&c.bytes);
    let main_body = body.bytes;

    let mut module = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let mut types = Code { bytes: Vec::new() };
    types.u32(FIXED_TYPES + call_types.len() as u32);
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
    types.op(0x60).u32(2).op(I32).op(F64).u32(1).op(F64);
    types.op(0x60).u32(3).op(I32).op(F64).op(I32).u32(1).op(F64);
    types
        .op(0x60)
        .u32(5)
        .op(I32)
        .op(F64)
        .op(I32)
        .op(I32)
        .op(F64)
        .u32(0);
    types
        .op(0x60)
        .u32(5)
        .op(I32)
        .op(F64)
        .op(I32)
        .op(F64)
        .op(I32)
        .u32(1)
        .op(F64);
    types.op(0x60).u32(2).op(I32).op(I32).u32(1).op(F64);
    types.op(0x60).u32(3).op(F64).op(I32).op(I32).u32(1).op(I32);
    for &n in &call_types {
        types.op(0x60).u32(n + 1);
        for _ in 0..=n {
            types.op(F64);
        }
        types.u32(1).op(F64);
    }
    section(&mut module, 1, &types.bytes);
    let mut imports = Code { bytes: Vec::new() };
    imports.u32(27 + mem.is_some() as u32 + direct_calls as u32);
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
        (b'l', 2),
        (b'n', 3),
        (b'o', 9),
        (b'p', 9),
        (b'q', 10),
        (b'r', 10),
        (b's', 11),
        (b'u', 12),
        (b'v', 9),
        (b'w', 12),
        (b'x', 8),
        (b'y', 13),
        (b'z', 13),
        (b'A', 14),
        (b'B', 7),
        (b'C', 6),
        (b'D', 2),
        (b'E', 7),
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
    if direct_calls {
        imports
            .u32(1)
            .op(b'h')
            .u32(1)
            .op(b't')
            .op(0x01)
            .op(0x70)
            .op(0x00)
            .u32(0);
    }
    section(&mut module, 2, &imports.bytes);
    section(&mut module, 3, &[2, 0, 1]);
    if direct_sites > 0 {
        let mut globals = Code { bytes: Vec::new() };
        globals.u32(2 * direct_sites);
        for _ in 0..direct_sites {
            globals.op(I32).op(0x01).i32c(0).op(0x0b);
            globals.op(I32).op(0x01).i32c(-1).op(0x0b);
        }
        section(&mut module, 6, &globals.bytes);
    }
    section(&mut module, 7, &[1, 1, b'f', 0x00, 28]);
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

fn compile<'gc>(
    method: Method<'gc>,
    scope: ScopeChain<'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Option<u32> {
    let name = || {
        let mut w = crate::string::WString::new();
        crate::avm2::function::display_function(&mut w, method);
        w.to_utf8_lossy().to_string()
    };
    if method.is_variadic() || method.is_function() {
        return None;
    }
    let filtered = FILTER.with(|f| {
        f.borrow().as_ref().is_some_and(|f| {
            let n = name();
            if let Some(skip) = f.strip_prefix('!') {
                skip.split(',').any(|p| n.contains(p))
            } else {
                !f.split(',').any(|p| n.contains(p))
            }
        })
    });
    if filtered {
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
                Some(class) if class == activation.avm2().class_defs().object => Ty::Any,
                None => Ty::Any,
                _ => return None,
            },
        };
        init.push(t);
    }
    while init.len() < num_locals as usize {
        init.push(Ty::Undef);
    }
    let ops = info.parsed_code.as_slice();
    let an = match analyze(activation, Some(scope), ops, init) {
        Ok(an) => an,
        Err(why) => {
            tracing::debug!("su-jit: reject {}: {}", name(), why);
            return None;
        }
    };
    let ret = an.ret?;
    let makes_calls = an.frame
        || ops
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
    let movie = method.owner_movie().as_ptr() as usize;
    let Some(wasm) = generate(
        ops,
        &an,
        num_params,
        num_locals,
        max_stack,
        layout.as_ref(),
        movie,
    ) else {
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
    GLOBAL_CONSTS.with(|g| {
        let mut g = g.borrow_mut();
        for o in &an.consts {
            let e = Entry::new(*o);
            if !g.iter().any(|x| x.base == e.base) {
                g.push(e);
            }
        }
    });
    let uses_outer = ops.iter().any(|op| matches!(op, Op::GetOuterScope { .. }));
    let ret_type_ok = match method.resolved_return_type() {
        None => true,
        Some(c) => {
            c.is_builtin_void()
                || c == activation.avm2().class_defs().number
                || c == activation.avm2().class_defs().boolean
        }
    };
    let params: Vec<ParamKind> = method
        .resolved_param_config()
        .iter()
        .map(|p| match p.param_type {
            None => ParamKind::Star,
            Some(c) if c == activation.avm2().class_defs().number => ParamKind::Number,
            Some(c) if is_object_class(activation, c) => {
                ParamKind::Obj(unsafe { std::mem::transmute::<Class<'_>, Class<'static>>(c) })
            }
            Some(_) => ParamKind::Other,
        })
        .collect();
    let direct = DirectInfo {
        needs_frame: makes_calls || an.frame,
        movie: method.owner_movie().as_ptr() as usize,
        ok: !uses_outer
            && ret_type_ok
            && matches!(ret, RetKind::Void | RetKind::Num | RetKind::Bool),
        ret,
        params,
    };
    DIRECT.with(|d| {
        let mut d = d.borrow_mut();
        if d.len() <= handle as usize {
            d.resize(
                handle as usize + 1,
                DirectInfo {
                    ok: false,
                    needs_frame: false,
                    movie: 0,
                    ret: RetKind::Void,
                    params: Vec::new(),
                },
            );
        }
        d[handle as usize] = direct;
    });
    Some(handle)
}
