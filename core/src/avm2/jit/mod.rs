mod analysis;
mod codegen;
mod memory;
mod runtime;
mod wasm;

pub use wasm::{ENTRY_EXPORT, HELPERS, IMPORT_MODULE, MEMORY_IMPORT};

pub use runtime::{
    helper_call_method, helper_call_native, helper_deopt_begin, helper_deopt_value,
    helper_get_number, helper_get_object, helper_push_arg, helper_set_slot, helper_status,
};

use crate::avm2::activation::Activation;
use crate::avm2::class::Class;
use crate::avm2::error::Error;
use crate::avm2::function::FunctionArgs;
use crate::avm2::method::Method;
use crate::avm2::object::Object;
use crate::avm2::object::{ClassObject, FunctionObject};
use crate::avm2::op::Op;
use crate::avm2::scope::ScopeChain;
use crate::avm2::value::Value;
use analysis::{RetKind, Ty, analyze};
use gc_arena::Mutation;
use runtime::{Entry, erase, to_value, with_runtime};
use std::cell::{Cell, RefCell};
use swf::avm2::types::MethodFlags as AbcMethodFlags;

pub trait JitBackend {
    fn instantiate(&self, wasm: &[u8]) -> Option<u32>;
    fn call(&self, handle: u32, args: &[f64]) -> Option<f64>;
    fn shares_memory(&self) -> bool {
        false
    }
}

thread_local! {
    static BACKEND: RefCell<Option<Box<dyn JitBackend>>> = const { RefCell::new(None) };
    static STATS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    static COMPILED: RefCell<Vec<CompiledInfo>> = const { RefCell::new(Vec::new()) };
    static DEOPTS: Cell<u32> = const { Cell::new(0) };
}

#[derive(Clone)]
struct CompiledInfo {
    ret: RetKind,
    makes_calls: bool,
    consts: Vec<Object<'static>>,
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

pub(super) fn loop_budget() -> i32 {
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

pub struct Invocation<'a, 'gc> {
    pub method: Method<'gc>,
    pub scope: ScopeChain<'gc>,
    pub receiver: Value<'gc>,
    pub arguments: FunctionArgs<'a, 'gc>,
    pub bound_superclass: Option<ClassObject<'gc>>,
    pub callee: Option<FunctionObject<'gc>>,
}

pub fn try_exec<'gc>(
    invocation: Invocation<'_, 'gc>,
    activation: &mut Activation<'_, 'gc>,
) -> Result<JitOutcome<'gc>, Error<'gc>> {
    let Invocation {
        method,
        receiver,
        arguments,
        ..
    } = invocation;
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

    let Some(info) = COMPILED.with(|c| c.borrow().get(handle as usize).cloned()) else {
        return Ok(JitOutcome::NotHandled);
    };
    let ret_kind = info.ret;
    let makes_calls = info.makes_calls;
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
    objects.extend(info.consts.iter().map(|o| Entry::new(*o)));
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
    let backend = BACKEND.with(|b| {
        b.borrow()
            .as_ref()
            .map(|b| b.as_ref() as *const dyn JitBackend)
    });
    let run = |act_ptr: *mut (), objects: Vec<Entry>| {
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
                invocation.scope,
                receiver,
                arguments,
                frame,
                invocation.bound_superclass,
                invocation.callee,
                caller_dxns,
            )
            .is_err()
        {
            own.cleanup();
            return Ok(JitOutcome::NotHandled);
        }
        own.context.avm2.push_call(own.gc(), method);
        let out = run(&mut own as *mut Activation<'_, 'gc> as *mut (), objects);
        own.context.avm2.pop_call(own.gc());
        own.cleanup();
        out
    } else {
        run(activation as *mut Activation<'_, 'gc> as *mut (), objects)
    };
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
        tracing::debug!("jit: deopt at ip {}", ip);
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
            tracing::debug!("jit: reject {}: {}", name(), why);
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
        memory::layout()
    } else {
        None
    };
    let progress = Cell::new(0);
    let Some(wasm) = codegen::generate(
        ops,
        &an,
        num_params,
        num_locals,
        max_stack,
        layout.as_ref(),
        &progress,
    ) else {
        let ip = progress.get();
        tracing::debug!(
            "jit: reject {}: codegen at ip {} {:?} {:?}",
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
    tracing::info!("jit: compiled {} ({} bytes)", name(), wasm.len());
    let info = CompiledInfo {
        ret,
        makes_calls,
        consts: an.consts.iter().map(|o| erase(*o)).collect(),
    };
    COMPILED.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() <= handle as usize {
            c.resize(handle as usize + 1, info.clone());
        }
        c[handle as usize] = info;
    });
    Some(handle)
}
