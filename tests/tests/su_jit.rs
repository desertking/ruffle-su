use std::cell::RefCell;
use std::rc::Rc;
use wasmi::{Engine, Func, Linker, Module, Store, Val};

type Compiled = Rc<(RefCell<Store<()>>, Func)>;

pub struct WasmiJit {
    engine: Engine,
    linker: Linker<()>,
    functions: RefCell<Vec<Compiled>>,
}

fn new_backend() -> Box<dyn ruffle_core::JitBackend> {
    let engine = Engine::default();
    let mut linker = <Linker<()>>::new(&engine);
    linker
        .func_wrap("h", "a", |h: f64, s: i32| -> f64 {
            ruffle_core::helper_get_num(h, s as u32)
        })
        .expect("link a")
        .func_wrap("h", "b", |h: f64, s: i32| -> f64 {
            ruffle_core::helper_get_obj(h, s as u32)
        })
        .expect("link b")
        .func_wrap("h", "c", |h: f64, s: i32, v: f64, k: i32| {
            ruffle_core::helper_set(h, s as u32, v, k as u32)
        })
        .expect("link c")
        .func_wrap("h", "d", |ip: i32| {
            ruffle_core::helper_deopt_begin(ip as u32)
        })
        .expect("link d")
        .func_wrap("h", "e", |k: i32, v: f64| {
            ruffle_core::helper_deopt_val(k as u32, v)
        })
        .expect("link e")
        .func_wrap("h", "g", |k: i32, v: f64| {
            ruffle_core::helper_arg(k as u32, v)
        })
        .expect("link g")
        .func_wrap("h", "i", |h: f64, d: i32, r: i32| -> f64 {
            ruffle_core::helper_call(h, d as u32, r as u32)
        })
        .expect("link i")
        .func_wrap("h", "j", || -> i32 { ruffle_core::helper_status() })
        .expect("link j")
        .func_wrap("h", "k", |id: i32| -> f64 {
            ruffle_core::helper_native(id as u32)
        })
        .expect("link k")
        .func_wrap("h", "l", |h: f64, s: i32| -> f64 {
            ruffle_core::helper_get_any(h, s as u32)
        })
        .expect("link l")
        .func_wrap("h", "n", |h: f64, s: i32, v: f64, k: i32| {
            ruffle_core::helper_set_coerce(h, s as u32, v, k as u32)
        })
        .expect("link n")
        .func_wrap("h", "o", |o: i32, v: f64| -> f64 {
            ruffle_core::helper_any_op(o as u32, v)
        })
        .expect("link o")
        .func_wrap("h", "p", |c: i32, v: f64| -> f64 {
            ruffle_core::helper_coerce(c as u32, v)
        })
        .expect("link p")
        .func_wrap("h", "q", |k: i32, r: f64, m: i32| -> f64 {
            ruffle_core::helper_call_prop(k as u32, r, m as u32)
        })
        .expect("link q")
        .func_wrap("h", "r", |k: i32, r: f64, m: i32| -> f64 {
            ruffle_core::helper_get_prop(k as u32, r, m as u32)
        })
        .expect("link r")
        .func_wrap("h", "s", |k: i32, r: f64, m: i32, vk: i32, v: f64| {
            ruffle_core::helper_set_prop(k as u32, r, m as u32, vk as u32, v)
        })
        .expect("link s")
        .func_wrap(
            "h",
            "u",
            |ka: i32, a: f64, kb: i32, b: f64, st: i32| -> f64 {
                ruffle_core::helper_equals(ka as u32, a, kb as u32, b, st as u32)
            },
        )
        .expect("link u")
        .func_wrap("h", "v", |i: i32, e: f64| -> f64 {
            ruffle_core::helper_outer(i as u32, e)
        })
        .expect("link v")
        .func_wrap(
            "h",
            "w",
            |ka: i32, a: f64, kb: i32, b: f64, u: i32| -> f64 {
                ruffle_core::helper_add(ka as u32, a, kb as u32, b, u as u32)
            },
        )
        .expect("link w")
        .func_wrap("h", "x", |id: i32| -> f64 {
            ruffle_core::helper_push_string(id as u32)
        })
        .expect("link x")
        .func_wrap("h", "y", |site: i32, rk: i32| -> f64 {
            ruffle_core::helper_exec(site as u32, rk as u32)
        })
        .expect("link y")
        .func_wrap("h", "z", |site: i32, push: i32| -> f64 {
            ruffle_core::helper_native_any(site as u32, push as u32)
        })
        .expect("link z")
        .func_wrap("h", "A", |h: f64, d: i32, s: i32| -> i32 {
            ruffle_core::helper_resolve(h, d as u32, s as u32)
        })
        .expect("link A")
        .func_wrap("h", "B", || -> i32 { ruffle_core::helper_pending() })
        .expect("link B")
        .func_wrap("h", "C", |h: f64, d: i32, s: i32| -> f64 {
            ruffle_core::helper_finish(h, d as u32, s as u32)
        })
        .expect("link C")
        .func_wrap("h", "D", |h: f64, d: i32| -> f64 {
            ruffle_core::helper_push_frame(h, d as u32)
        })
        .expect("link D")
        .func_wrap("h", "E", || -> i32 { ruffle_core::helper_pop_frame() })
        .expect("link E");
    Box::new(WasmiJit {
        engine,
        linker,
        functions: RefCell::new(Vec::new()),
    })
}

impl ruffle_core::JitBackend for WasmiJit {
    fn instantiate(&self, wasm: &[u8]) -> Option<u32> {
        let module = match Module::new(&self.engine, wasm) {
            Ok(module) => module,
            Err(e) => panic!("su-jit produced an invalid module: {e}"),
        };
        let mut store = Store::new(&self.engine, ());
        let instance = self
            .linker
            .instantiate_and_start(&mut store, &module)
            .expect("instantiate");
        let func = instance.get_func(&store, "f")?;
        let mut functions = self.functions.borrow_mut();
        functions.push(Rc::new((RefCell::new(store), func)));
        Some(functions.len() as u32 - 1)
    }

    fn call(&self, handle: u32, args: &[f64]) -> Option<f64> {
        let entry = self.functions.borrow().get(handle as usize)?.clone();
        let (store, func) = &*entry;
        let func = *func;
        let inputs: Vec<Val> = args.iter().map(|&a| Val::F64(a.into())).collect();
        let mut out = [Val::F64(0.0.into())];
        let mut store = store.try_borrow_mut().ok()?;
        func.call(&mut *store, &inputs, &mut out).ok()?;
        match out[0] {
            Val::F64(v) => Some(f64::from(v)),
            _ => None,
        }
    }
}

pub fn install_from_env() {
    if std::env::var_os("RUFFLE_SU_JIT_TEST").is_some() {
        ruffle_core::set_jit_backend_factory(new_backend, 0, 5000);
    }
}
