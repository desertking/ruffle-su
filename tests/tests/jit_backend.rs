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
    let linker = <Linker<()>>::new(&engine);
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
            Err(e) => panic!("jit produced an invalid module: {e}"),
        };
        let mut store = Store::new(&self.engine, ());
        let instance = self
            .linker
            .instantiate_and_start(&mut store, &module)
            .expect("instantiate");
        let func = instance.get_func(&store, ruffle_core::JIT_ENTRY_EXPORT)?;
        let mut functions = self.functions.borrow_mut();
        functions.push(Rc::new((RefCell::new(store), func)));
        Some(functions.len() as u32 - 1)
    }

    fn call(&self, handle: u32, args: &[f64]) -> Option<f64> {
        let entry = self.functions.borrow().get(handle as usize)?.clone();
        let (store, func) = &*entry;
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
    if std::env::var_os("RUFFLE_JIT_TEST").is_some() {
        ruffle_core::set_jit_backend_factory(new_backend, 0, 5000);
    }
}
