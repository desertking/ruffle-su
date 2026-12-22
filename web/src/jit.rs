use js_sys::{Array, Function, Object, Reflect, Uint8Array, WebAssembly};
use std::cell::RefCell;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};

#[wasm_bindgen]
pub fn su_jit_get_num(handle: f64, slot: u32) -> f64 {
    ruffle_core::helper_get_num(handle, slot)
}

#[wasm_bindgen]
pub fn su_jit_get_obj(handle: f64, slot: u32) -> f64 {
    ruffle_core::helper_get_obj(handle, slot)
}

#[wasm_bindgen]
pub fn su_jit_set(handle: f64, slot: u32, value: f64, kind: u32) {
    ruffle_core::helper_set(handle, slot, value, kind)
}

#[wasm_bindgen]
pub fn su_jit_arg(kind: u32, value: f64) {
    ruffle_core::helper_arg(kind, value)
}

#[wasm_bindgen]
pub fn su_jit_call(handle: f64, disp: u32, result_kind: u32) -> f64 {
    ruffle_core::helper_call(handle, disp, result_kind)
}

#[wasm_bindgen]
pub fn su_jit_native(id: u32) -> f64 {
    ruffle_core::helper_native(id)
}

#[wasm_bindgen]
pub fn su_jit_get_any(handle: f64, slot: u32) -> f64 {
    ruffle_core::helper_get_any(handle, slot)
}

#[wasm_bindgen]
pub fn su_jit_set_coerce(handle: f64, slot: u32, value: f64, kind: u32) {
    ruffle_core::helper_set_coerce(handle, slot, value, kind)
}

#[wasm_bindgen]
pub fn su_jit_any_op(op: u32, idx: f64) -> f64 {
    ruffle_core::helper_any_op(op, idx)
}

#[wasm_bindgen]
pub fn su_jit_coerce(class_id: u32, idx: f64) -> f64 {
    ruffle_core::helper_coerce(class_id, idx)
}

#[wasm_bindgen]
pub fn su_jit_call_prop(recv_kind: u32, recv: f64, mn: u32) -> f64 {
    ruffle_core::helper_call_prop(recv_kind, recv, mn)
}

#[wasm_bindgen]
pub fn su_jit_get_prop(recv_kind: u32, recv: f64, mn: u32) -> f64 {
    ruffle_core::helper_get_prop(recv_kind, recv, mn)
}

#[wasm_bindgen]
pub fn su_jit_set_prop(recv_kind: u32, recv: f64, mn: u32, value_kind: u32, value: f64) {
    ruffle_core::helper_set_prop(recv_kind, recv, mn, value_kind, value)
}

#[wasm_bindgen]
pub fn su_jit_equals(ka: u32, a: f64, kb: u32, b: f64, strict: u32) -> f64 {
    ruffle_core::helper_equals(ka, a, kb, b, strict)
}

#[wasm_bindgen]
pub fn su_jit_outer(index: u32, expected: f64) -> f64 {
    ruffle_core::helper_outer(index, expected)
}

#[wasm_bindgen]
pub fn su_jit_add(ka: u32, a: f64, kb: u32, b: f64, unused: u32) -> f64 {
    ruffle_core::helper_add(ka, a, kb, b, unused)
}

#[wasm_bindgen]
pub fn su_jit_push_string(id: u32) -> f64 {
    ruffle_core::helper_push_string(id)
}

#[wasm_bindgen]
pub fn su_jit_exec(site: u32, result_kind: u32) -> f64 {
    ruffle_core::helper_exec(site, result_kind)
}

#[wasm_bindgen]
pub fn su_jit_native_any(site: u32, push: u32) -> f64 {
    ruffle_core::helper_native_any(site, push)
}

#[wasm_bindgen]
pub fn su_jit_resolve(handle: f64, disp: u32, site: u32) -> i32 {
    ruffle_core::helper_resolve(handle, disp, site)
}

#[wasm_bindgen]
pub fn su_jit_pending() -> i32 {
    ruffle_core::helper_pending()
}

#[wasm_bindgen]
pub fn su_jit_finish(handle: f64, disp: u32, site: u32) -> f64 {
    ruffle_core::helper_finish(handle, disp, site)
}

#[wasm_bindgen]
pub fn su_jit_push_frame(handle: f64, disp: u32) -> f64 {
    ruffle_core::helper_push_frame(handle, disp)
}

#[wasm_bindgen]
pub fn su_jit_pop_frame() -> i32 {
    ruffle_core::helper_pop_frame()
}

#[wasm_bindgen]
pub fn su_jit_status() -> i32 {
    ruffle_core::helper_status()
}

#[wasm_bindgen]
pub fn su_jit_deopt_begin(ip: u32) {
    ruffle_core::helper_deopt_begin(ip)
}

#[wasm_bindgen]
pub fn su_jit_deopt_val(kind: u32, value: f64) {
    ruffle_core::helper_deopt_val(kind, value)
}

fn helper_imports(table: &WebAssembly::Table) -> Option<Object> {
    let exports = wasm_bindgen::exports();
    let helpers = Object::new();
    for (key, name) in [
        ("a", "su_jit_get_num"),
        ("b", "su_jit_get_obj"),
        ("c", "su_jit_set"),
        ("d", "su_jit_deopt_begin"),
        ("e", "su_jit_deopt_val"),
        ("g", "su_jit_arg"),
        ("i", "su_jit_call"),
        ("j", "su_jit_status"),
        ("k", "su_jit_native"),
        ("l", "su_jit_get_any"),
        ("n", "su_jit_set_coerce"),
        ("o", "su_jit_any_op"),
        ("p", "su_jit_coerce"),
        ("q", "su_jit_call_prop"),
        ("r", "su_jit_get_prop"),
        ("s", "su_jit_set_prop"),
        ("u", "su_jit_equals"),
        ("v", "su_jit_outer"),
        ("w", "su_jit_add"),
        ("x", "su_jit_push_string"),
        ("y", "su_jit_exec"),
        ("z", "su_jit_native_any"),
        ("A", "su_jit_resolve"),
        ("B", "su_jit_pending"),
        ("C", "su_jit_finish"),
        ("D", "su_jit_push_frame"),
        ("E", "su_jit_pop_frame"),
    ] {
        let f = Reflect::get(&exports, &JsValue::from_str(name)).ok()?;
        if !f.is_function() {
            return None;
        }
        Reflect::set(&helpers, &JsValue::from_str(key), &f).ok()?;
    }
    Reflect::set(&helpers, &JsValue::from_str("m"), &wasm_bindgen::memory()).ok()?;
    Reflect::set(&helpers, &JsValue::from_str("t"), table).ok()?;
    let imports = Object::new();
    Reflect::set(&imports, &JsValue::from_str("h"), &helpers).ok()?;
    Some(imports)
}

#[derive(Default)]
pub struct WebJit {
    functions: RefCell<Vec<Function>>,
    imports: RefCell<Option<Object>>,
    table: RefCell<Option<WebAssembly::Table>>,
}

impl ruffle_core::JitBackend for WebJit {
    fn shares_memory(&self) -> bool {
        true
    }

    fn supports_direct_calls(&self) -> bool {
        Reflect::get(
            &js_sys::global(),
            &JsValue::from_str("RUFFLE_SU_JIT_NODIRECT"),
        )
        .map(|v| !v.is_truthy())
        .unwrap_or(true)
    }

    fn instantiate(&self, wasm: &[u8]) -> Option<u32> {
        let bytes = Uint8Array::from(wasm);
        let module = match WebAssembly::Module::new(&bytes.into()) {
            Ok(module) => module,
            Err(e) => {
                tracing::warn!("su-jit: module rejected: {:?}", e);
                return None;
            }
        };
        let table = {
            let mut table = self.table.borrow_mut();
            if table.is_none() {
                let descriptor = Object::new();
                Reflect::set(
                    &descriptor,
                    &JsValue::from_str("element"),
                    &JsValue::from_str("anyfunc"),
                )
                .ok()?;
                Reflect::set(
                    &descriptor,
                    &JsValue::from_str("initial"),
                    &JsValue::from_f64(0.0),
                )
                .ok()?;
                *table = WebAssembly::Table::new(&descriptor).ok();
            }
            table.clone()?
        };
        let imports = {
            let mut cached = self.imports.borrow_mut();
            if cached.is_none() {
                *cached = helper_imports(&table);
            }
            cached.clone()?
        };
        let instance = match WebAssembly::Instance::new(&module, &imports) {
            Ok(instance) => instance,
            Err(e) => {
                tracing::warn!("su-jit: instantiate failed: {:?}", e);
                return None;
            }
        };
        let function = Reflect::get(&instance.exports(), &JsValue::from_str("f"))
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let mut functions = self.functions.borrow_mut();
        let index = functions.len() as u32;
        if table.length() <= index {
            table.grow(index + 1 - table.length()).ok()?;
        }
        table.set(index, &function).ok()?;
        functions.push(function);
        Some(functions.len() as u32 - 1)
    }

    fn call(&self, handle: u32, args: &[f64]) -> Option<f64> {
        let function = self.functions.borrow().get(handle as usize)?.clone();
        let this = JsValue::UNDEFINED;
        let result = match *args {
            [] => function.call0(&this),
            [a] => function.call1(&this, &JsValue::from_f64(a)),
            [a, b] => function.call2(&this, &JsValue::from_f64(a), &JsValue::from_f64(b)),
            [a, b, c] => function.call3(
                &this,
                &JsValue::from_f64(a),
                &JsValue::from_f64(b),
                &JsValue::from_f64(c),
            ),
            _ => {
                let array = Array::new();
                for &arg in args {
                    array.push(&JsValue::from_f64(arg));
                }
                function.apply(&this, &array)
            }
        };
        result.ok()?.as_f64()
    }
}

fn new_backend() -> Box<dyn ruffle_core::JitBackend> {
    Box::new(WebJit::default())
}

pub fn install_if_enabled() {
    let global = js_sys::global();
    let enabled = Reflect::get(&global, &JsValue::from_str("RUFFLE_SU_JIT"))
        .map(|v| v.is_truthy())
        .unwrap_or(false);
    if !enabled {
        return;
    }
    let threshold = Reflect::get(&global, &JsValue::from_str("RUFFLE_SU_JIT_THRESHOLD"))
        .ok()
        .and_then(|v| v.as_f64());
    match threshold {
        Some(t) => ruffle_core::set_jit_backend_factory(new_backend, t as u16, 5000),
        None => ruffle_core::set_jit_backend(Some(new_backend())),
    }
    tracing::info!(
        "su-jit: enabled, layout {}",
        ruffle_core::jit_layout_debug()
    );
}
