# AVM2 baseline JIT (experimental, web only, opt-in)

This document describes an experimental baseline JIT for AVM2 bytecode on the
web player. It translates hot, statically typed methods into small
WebAssembly modules and runs them instead of the interpreter. It is disabled
unless the embedding page turns it on, and every method it cannot handle keeps
running in the interpreter exactly as before.

The JIT builds on the output of the verifier and optimizer described in
[avm2-verifying-optimizing.md](avm2-verifying-optimizing.md). It does not
re-derive any semantics: it only accepts ops whose behaviour is fully
determined by the static types the optimizer already proved, and it rejects
everything else.

## Table of Contents

* [Goal](#goal)
* [Status and relation to upstream](#status-and-relation-to-upstream)
* [Enabling and disabling](#enabling-and-disabling)
* [Architecture](#architecture)
  * [When a method is compiled](#when-a-method-is-compiled)
  * [Type analysis](#type-analysis)
  * [Code generation](#code-generation)
  * [Entry and exit](#entry-and-exit)
  * [Runtime helpers](#runtime-helpers)
  * [Deoptimization](#deoptimization)
  * [Inline slot access](#inline-slot-access)
* [Safety guarantees](#safety-guarantees)
* [Limits](#limits)
* [Measurements](#measurements)
* [Testing](#testing)
* [Change set](#change-set)

## Goal

Physics- and math-heavy AS3 games spend most of a frame in
`avm2::function::exec`. In Sushi Cat (Glaze physics engine), about half of the
busy time on a CPU-throttled Chrome is the interpreter, dominated by
`GetSlot`, `GetLocal` and floating point arithmetic in a few methods such as
`PinJoint.ApplyImpuse`. The interpreter has to dispatch every op and box every
intermediate value; for typed numeric code most of that work is avoidable.

The goal is a JIT that

* speeds up exactly this kind of code,
* can never change observable behaviour (same results, same errors, same
  stack traces, same side effects),
* is small enough to review, and can be switched off completely.

## Status and relation to upstream

No issue, pull request or discussion in `ruffle-rs/ruffle` describes a plan or
an agreed design for a JIT (searched 2026-12-22). Related:

* ruffle-rs/ruffle#24967 – AS3 execution speed on large data.
* ruffle-rs/ruffle#24160 – an idea list that also mentioned a JIT; closed by a
  maintainer as too broad.
* Ruffle already distinguishes "interpreter" and "JIT" *semantics* of avmplus
  (`Activation::is_interpreter`, e.g. ruffle-rs/ruffle#24890). This JIT does
  not affect that flag: compiled code must behave like Ruffle's interpreter,
  and every helper that runs AVM2 code does so through the normal interpreter
  entry points.

Because of that, the design deliberately stays a *baseline* JIT: no
speculation across calls, no inlining, no register allocation beyond Wasm
locals, and a strict fallback to the interpreter.

## Enabling and disabling

* Web: set `window.RUFFLE_JIT = true` before `ruffle.js` is loaded. Without it
  no backend is installed and `try_exec` returns immediately.
  `window.RUFFLE_JIT_THRESHOLD = 0` additionally compiles every method on its
  first call; it is meant for differential testing in a browser.
* Desktop: there is no backend; the JIT is never active.
* Tests: the conformance test runner has a `jit` feature that installs a
  [wasmi](https://github.com/wasmi-labs/wasmi) backend. With
  `RUFFLE_JIT_TEST=1` every verified method is compiled on its first call
  (threshold 0) and loops give up after 5000 iterations, so that the fallback
  paths are exercised:

  ```
  RUFFLE_JIT_TEST=1 cargo test -p tests --features jit --test tests
  ```

## Architecture

The code lives in `core/src/avm2/jit/`:

| File          | Purpose                                                        |
|---------------|----------------------------------------------------------------|
| `mod.rs`      | Public API, call counting, `try_exec`, `compile`               |
| `analysis.rs` | Abstract interpretation of the optimized ops                   |
| `codegen.rs`  | Wasm function body generation                                  |
| `wasm.rs`     | Minimal Wasm binary encoder, helper import table               |
| `runtime.rs`  | Helpers called from compiled code, value conversion            |
| `memory.rs`   | Layout probe and inline slot access (web backend)              |

The backend is a trait implemented outside of `core`:

```rust
pub trait JitBackend {
    fn instantiate(&self, wasm: &[u8]) -> Option<u32>;
    fn call(&self, handle: u32, args: &[f64]) -> Option<f64>;
    fn shares_memory(&self) -> bool { false }
}
```

`web/src/jit.rs` implements it with `WebAssembly.Module`/`Instance`;
`tests/tests/jit_backend.rs` implements it with wasmi.

### When a method is compiled

`function::exec` calls `jit::try_exec` for every bytecode method. A method
starts in `JitState::Counting(0)`. After 32 calls (and once the method has
been verified) `compile` runs once; the method becomes `Compiled(handle)` or
`Failed`. A failed method never tries again and costs one `Cell` read per call.

`compile` rejects methods that need an activation object, set a default XML
namespace, have exception handlers, are variadic or free functions, or have
more than 8 parameters.

### Type analysis

`analysis::analyze` walks the optimized op list with a work list, tracking for
every op the types of all locals and stack entries:

* `Num` (Number, int, uint – all held as `f64`), `Bool`,
* `Obj(class)` – an object of a statically known class, or `null`,
* `Null`, `Undef`, and `Mixed` for merge points with conflicting types.

An object type only merges with `null`; two different classes give `Mixed`. An
op is accepted only if its inputs have types for which the result is
fully determined; otherwise the whole method is rejected with a debug log
naming the op. A backwards liveness pass marks locals that are dead at a
point, so a dead `Mixed` local does not block compilation.

### Code generation

Each compiled method becomes one Wasm module with one exported function `run`:

* parameters: the receiver and the declared parameters, all `f64`,
* locals: one `f64` per AVM2 local and per stack slot, plus a block index and
  a loop budget,
* control flow: a `loop` containing a `br_table` over the basic blocks found
  by the analysis; jumps set the block index and branch.

Numbers are `f64`; `int`/`uint` arithmetic goes through an exact `ToInt32`
helper function inside the module. Booleans are `0.0`/`1.0`. Objects are the
address of their `ScriptObjectData` (all object kinds start with it), `null`
is `-1`.

Within a basic block, loads of the same slot of the same value are cached
(simple value numbering); any store to that slot index or any call clears the
cache.

### Entry and exit

`try_exec` converts the arguments: numbers to `f64` (truncating for
`int`/`uint` like the interpreter's coercion), objects to their address after
checking `is_of_type` against the parameter class. If any argument does not
fit, the interpreter runs the call instead. The result is converted back by
the statically known return kind and then coerced to the declared return type,
just like `ReturnValue` does.

### Runtime helpers

Compiled code imports a fixed set of helpers from the module `ruffle`
(`wasm::HELPERS`):

| Helper        | Purpose                                                     |
|---------------|-------------------------------------------------------------|
| `get_number`  | read a Number/int/uint/Boolean slot                         |
| `get_object`  | read an object slot, register the object for this call      |
| `set_slot`    | write a slot (the value is already coerced)                 |
| `deopt_begin`, `deopt_value` | hand the frame state to the interpreter      |
| `push_arg`, `call_method`, `status` | call another method through AVM2      |
| `call_native` | call a `Math` function with numeric arguments               |

`call_method` performs a normal `call_method_with_args`, so callees run in the
interpreter or in their own compiled code. Errors thrown by callees are stored
and returned from `try_exec` as the same `Error`. A method that calls other
methods runs with its own `Activation` (created with `init_from_method`) and is
pushed on the AVM2 call stack, so callees see the right caller domain and stack
traces are identical.

### Deoptimization

When compiled code reaches a situation it cannot handle, it stops *before*
executing the op and hands its exact state to the interpreter:

* a `null` receiver for a slot access or call (the interpreter then raises the
  usual TypeError 1009),
* an object slot that holds something other than an object or `null`,
* an exhausted loop budget (1,000,000 backward jumps per call), so that the
  interpreter's script timeout keeps working.

The code calls `deopt_begin(ip)` and `deopt_value(kind, value)` for every local
and stack entry, then returns. `try_exec` converts those values back and
returns `JitOutcome::Resume`; `function::exec` creates the activation as usual,
stores the locals and stack and continues with `run_actions_from(method, ip)`.
Side effects done before that point are kept, nothing runs twice.

### Inline slot access

With the web backend the compiled module imports Ruffle's own linear memory.
At startup `memory::probe_layout` determines, on wasm32 only, where
`ScriptObjectData` keeps its slot pointer and how `Value::Number` and
`Value::Integer` are laid out (by writing known values and finding their
bytes). If anything does not match the expectation the probe returns `None`
and all slot access goes through the helpers. Otherwise Number and int slots
are read and written directly; a read that finds another value variant falls
back to `get_number`.

## Safety guarantees

* **Opt-in and isolated.** Without a backend `try_exec` returns `NotHandled`
  immediately. Nothing else in the player changes.
* **Reject instead of guess.** Every op is either implemented with the exact
  interpreter semantics for the proven types, or the method stays interpreted.
* **No partial execution.** A call either completes in compiled code, returns
  an error from a callee, or resumes in the interpreter at the exact op.
* **Garbage collection.** Compiled code only runs inside a single mutation;
  gc-arena never collects inside a mutation, so object addresses and the
  per-call object table stay valid for the whole call and are discarded
  afterwards. Values are never kept between calls.
* **Unsafe code** is limited to lifetime erasure of `Object`/`Error` for the
  duration of one call, rebuilding a `Gc<ScriptObjectData>` from an address
  that was handed out during the same call, and the memory layout probe.

## Limits

* Web only; desktop and the extension use the interpreter.
* Only statically typed code is compiled: untyped (`*`) values, strings,
  dynamic property access, scope lookups, closures, `try`/`catch`, `for in`
  and object allocation keep the whole method interpreted.
* Every compiled call still crosses the JS boundary once (`Function.call` from
  Rust), and calls between compiled methods go through `call_method`.
* The layout probe relies on rustc's current enum layout; it fails safe.

## Measurements

Sushi Cat, Windows Chrome, CPU throttled ×4, 12 s of play, three interleaved
runs each (frame time: lower is better; interpreter share: lower is better):

| Build              | Mean frame time | Interpreter share of busy time |
|--------------------|-----------------|--------------------------------|
| without JIT        | 28–42 ms        | ~50 %                          |
| with JIT (this stack) | 26–28 ms     | ~13 %                          |

Bloons TD5 and Sniper Team (both mostly render bound) were unchanged within
noise. Measurements on a shared machine vary by ±20 %; compare runs from the
same session only.

## Testing

* `tests/tests/swfs/avm2/jit_*` cover the supported ops, loops that exhaust the
  budget, object fields, `null` receivers in the middle of a method with side
  effects, calls, recursion, errors thrown by callees, `Math`, object identity
  and load caching with aliasing references.
* The whole AVM2 conformance suite doubles as a differential test: with
  `RUFFLE_JIT_TEST=1` every method that can be compiled is compiled, and every
  expected output must still match.
* The inline memory path only exists in the web build. It was checked by
  running 600 AVM2 conformance SWFs in Chromium with the JIT forced on
  (threshold 0) and comparing their trace output with the JIT turned off;
  there were no differences.

## Change set

The implementation is split into four steps, each with its own tests:

1. Infrastructure and pure numeric methods (no objects, no side effects; an
   exhausted loop budget simply lets the interpreter rerun the call).
2. Typed objects: receiver, object parameters, slot reads and writes, object
   identity, block-local load caching, deoptimization with resume in the
   interpreter.
3. Calls: `callmethod` through AVM2, `Math` natives, script globals,
   own activation and call stack entry for calling methods.
4. Web: inline slot access in shared memory.
