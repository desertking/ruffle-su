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
        .expect("link k");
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
