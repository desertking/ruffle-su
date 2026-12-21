use js_sys::{Array, Function, Object, Reflect, Uint8Array, WebAssembly};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};

#[derive(Default)]
pub struct WebJit {
    functions: RefCell<Vec<Function>>,
}

impl ruffle_core::JitBackend for WebJit {
    fn instantiate(&self, wasm: &[u8]) -> Option<u32> {
        let bytes = Uint8Array::from(wasm);
        let module = match WebAssembly::Module::new(&bytes.into()) {
            Ok(module) => module,
            Err(e) => {
                tracing::warn!("su-jit: module rejected: {:?}", e);
                return None;
            }
        };
        let instance = WebAssembly::Instance::new(&module, &Object::new()).ok()?;
        let function = Reflect::get(&instance.exports(), &JsValue::from_str("f"))
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let mut functions = self.functions.borrow_mut();
        functions.push(function);
        tracing::info!(
            "su-jit: compiled method #{} ({} bytes)",
            functions.len(),
            wasm.len()
        );
        Some(functions.len() as u32 - 1)
    }

    fn call(&self, handle: u32, args: &[f64]) -> Option<f64> {
        let functions = self.functions.borrow();
        let function = functions.get(handle as usize)?;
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

pub fn install_if_enabled() {
    let enabled = Reflect::get(&js_sys::global(), &JsValue::from_str("RUFFLE_SU_JIT"))
        .map(|v| v.is_truthy())
        .unwrap_or(false);
    if enabled {
        ruffle_core::set_jit_backend(Some(Box::new(WebJit::default())));
        tracing::info!("su-jit: enabled");
    }
}
