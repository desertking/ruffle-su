use crate::avm2::object::{Object, ScriptObjectData, ScriptObjectWrapper, TObject};
use crate::avm2::value::Value;
use gc_arena::{Gc, Mutation};
use std::cell::UnsafeCell;

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub(super) object: Object<'static>,
    pub(super) base: f64,
}

impl Entry {
    pub(super) fn new(object: Object<'_>) -> Self {
        let object = erase(object);
        Entry {
            object,
            base: Gc::as_ptr(object.gc_base()) as usize as f64,
        }
    }
}

pub(super) fn base_of(handle: f64) -> Option<ScriptObjectWrapper<'static>> {
    if handle > 0.0 {
        let ptr = handle as usize as *const ScriptObjectData<'static>;
        Some(ScriptObjectWrapper(unsafe { Gc::from_ptr(ptr) }))
    } else {
        None
    }
}

pub(super) fn find_object(rt: &Runtime, handle: f64) -> Option<Object<'static>> {
    rt.objects
        .iter()
        .rev()
        .find(|e| e.base == handle)
        .map(|e| e.object)
}

pub(super) struct Runtime {
    pub(super) objects: Vec<Entry>,
    pub(super) spare: Vec<Entry>,
    pub(super) mc: *const Mutation<'static>,
    pub(super) deopt: Option<(u32, Vec<(u32, f64)>)>,
    pub(super) bad: bool,
}

thread_local! {
    static RUNTIME: UnsafeCell<Runtime> = const {
        UnsafeCell::new(Runtime {
            objects: Vec::new(),
            spare: Vec::new(),
            mc: std::ptr::null(),
            deopt: None,
            bad: false,
        })
    };
}

pub(super) fn with_runtime<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RUNTIME.with(|rt| f(unsafe { &mut *rt.get() }))
}

pub(super) const MAX_OBJECTS: usize = 1 << 20;

pub fn helper_get_number(handle: f64, slot: u32) -> f64 {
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

pub fn helper_get_object(handle: f64, slot: u32) -> f64 {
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

pub fn helper_set_slot(handle: f64, slot: u32, value: f64, kind: u32) {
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

pub fn helper_deopt_begin(ip: u32) {
    with_runtime(|rt| rt.deopt = Some((ip, Vec::new())));
}

pub fn helper_deopt_value(kind: u32, value: f64) {
    with_runtime(|rt| {
        if let Some((_, values)) = &mut rt.deopt {
            values.push((kind, value));
        }
    });
}

pub(super) fn erase(o: Object<'_>) -> Object<'static> {
    unsafe { std::mem::transmute::<Object<'_>, Object<'static>>(o) }
}

pub(super) fn unerase<'gc>(o: Object<'static>) -> Object<'gc> {
    unsafe { std::mem::transmute::<Object<'static>, Object<'gc>>(o) }
}

pub(super) fn to_value<'gc>(objects: &[Entry], kind: u32, v: f64) -> Value<'gc> {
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
