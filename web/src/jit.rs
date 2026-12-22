use js_sys::{Array, Function, Object, Reflect, Uint8Array, WebAssembly};
use std::cell::RefCell;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};

#[wasm_bindgen]
pub fn ruffle_jit_get_number(handle: f64, slot: u32) -> f64 {
    ruffle_core::helper_get_number(handle, slot)
}

#[wasm_bindgen]
pub fn ruffle_jit_get_object(handle: f64, slot: u32) -> f64 {
    ruffle_core::helper_get_object(handle, slot)
}

#[wasm_bindgen]
pub fn ruffle_jit_set_slot(handle: f64, slot: u32, value: f64, kind: u32) {
    ruffle_core::helper_set_slot(handle, slot, value, kind)
}

#[wasm_bindgen]
pub fn ruffle_jit_deopt_begin(ip: u32) {
    ruffle_core::helper_deopt_begin(ip)
}

#[wasm_bindgen]
pub fn ruffle_jit_deopt_value(kind: u32, value: f64) {
    ruffle_core::helper_deopt_value(kind, value)
}

#[wasm_bindgen]
pub fn ruffle_jit_push_arg(kind: u32, value: f64) {
    ruffle_core::helper_push_arg(kind, value)
}

#[wasm_bindgen]
pub fn ruffle_jit_call_method(handle: f64, disp: u32, result_kind: u32) -> f64 {
    ruffle_core::helper_call_method(handle, disp, result_kind)
}

#[wasm_bindgen]
pub fn ruffle_jit_status() -> i32 {
    ruffle_core::helper_status()
}

#[wasm_bindgen]
pub fn ruffle_jit_call_native(id: u32) -> f64 {
    ruffle_core::helper_call_native(id)
}

fn helper_imports() -> Option<Object> {
    let exports = wasm_bindgen::exports();
    let helpers = Object::new();
    for (name, _) in ruffle_core::JIT_HELPERS {
        let f = Reflect::get(&exports, &JsValue::from_str(&format!("ruffle_jit_{name}"))).ok()?;
        if !f.is_function() {
            return None;
        }
        Reflect::set(&helpers, &JsValue::from_str(name), &f).ok()?;
    }
    Reflect::set(
        &helpers,
        &JsValue::from_str(ruffle_core::JIT_MEMORY_IMPORT),
        &wasm_bindgen::memory(),
    )
    .ok()?;
    let imports = Object::new();
    Reflect::set(
        &imports,
        &JsValue::from_str(ruffle_core::JIT_IMPORT_MODULE),
        &helpers,
    )
    .ok()?;
    Some(imports)
}

#[derive(Default)]
pub struct WebJit {
    functions: RefCell<Vec<Function>>,
    imports: RefCell<Option<Object>>,
}

impl ruffle_core::JitBackend for WebJit {
    fn shares_memory(&self) -> bool {
        true
    }

    fn instantiate(&self, wasm: &[u8]) -> Option<u32> {
        let bytes = Uint8Array::from(wasm);
        let module = match WebAssembly::Module::new(&bytes.into()) {
            Ok(module) => module,
            Err(e) => {
                tracing::warn!("jit: module rejected: {:?}", e);
                return None;
            }
        };
        let imports = {
            let mut cached = self.imports.borrow_mut();
            if cached.is_none() {
                *cached = helper_imports();
            }
            cached.clone()?
        };
        let instance = match WebAssembly::Instance::new(&module, &imports) {
            Ok(instance) => instance,
            Err(e) => {
                tracing::warn!("jit: instantiate failed: {:?}", e);
                return None;
            }
        };
        let function = Reflect::get(
            &instance.exports(),
            &JsValue::from_str(ruffle_core::JIT_ENTRY_EXPORT),
        )
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
        let mut functions = self.functions.borrow_mut();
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
    let enabled = Reflect::get(&global, &JsValue::from_str("RUFFLE_JIT"))
        .map(|v| v.is_truthy())
        .unwrap_or(false);
    if !enabled {
        return;
    }
    let threshold = Reflect::get(&global, &JsValue::from_str("RUFFLE_JIT_THRESHOLD"))
        .ok()
        .and_then(|v| v.as_f64());
    match threshold {
        Some(threshold) => {
            ruffle_core::set_jit_backend_factory(new_backend, threshold as u16, 1_000_000)
        }
        None => ruffle_core::set_jit_backend(Some(new_backend())),
    }
    tracing::info!("jit: enabled");
}
