//! Browser sandbox: runs WasmGameQueue game logic components on the browser's own WebAssembly
//! engine (`js_sys::WebAssembly`) with a host-side Canonical ABI.

use crate::abi::{self, AbiError, CoreTy, CoreVal, GuestMemory, MemReader, Ty, Val};
use crate::wit;
use js_sys::{Array, BigInt, Function, Object, Reflect, Uint8Array, WebAssembly};
use wasm_bindgen::{JsCast, JsValue};
use wasm_game_queue_protocol::{
    CanonicalTrapCode, CommandOutcome, ComponentDescriptor, DomainCommand, DomainRejection,
    EventSchedule, ExecutionProfile, GuestStateSnapshot, LifecycleFailure, LogicalClock, SemVer,
    SessionInit, Sha256Digest, StaticDataPack, StructuredValue, TickOutcome, ValueNode,
    WASM_PAGE_SIZE_BYTES,
};
use wasm_game_queue_runtime::{
    ComponentTrapError, GameComponentInstance, GameComponentSandboxFactory,
    WasmDeterministicValidator,
};

const INTERFACE: &str = "wasm-game-queue:core/guest-logic@0.1.0";
const COMPONENT_VERSION: [u8; 4] = [0x0d, 0x00, 0x01, 0x00];
const CORE_MODULE_SECTION: u8 = 1;

/// Sandbox factory for `wasm32-unknown-unknown` hosts running in a browser.
///
/// The component is validated with [`WasmDeterministicValidator`], its single core module is
/// compiled by the browser, and every `guest-logic` call is lifted and lowered here following
/// the Canonical ABI. Compilation is synchronous, so run the sequencer in a Web Worker: browsers
/// refuse to compile modules larger than 4 KiB synchronously on the main thread.
///
/// Differences from the Wasmtime sandbox: `fuel_per_call` and `max_wasm_stack_bytes` are not
/// enforced (browsers expose neither), and NaN bit patterns produced by guest arithmetic are not
/// canonicalized, so guests must keep float results free of NaN to stay deterministic across hosts.
/// `max_linear_memory_pages` is enforced after every call.
#[derive(Clone, Debug, Default)]
pub struct BrowserComponentSandboxFactory;

impl BrowserComponentSandboxFactory {
    pub fn new() -> Self {
        Self
    }
}

fn instantiation_failed(message: impl Into<String>) -> LifecycleFailure {
    LifecycleFailure::new("ComponentInstantiationFailed", message)
}

fn js_message(err: &JsValue) -> String {
    if let Some(e) = err.dyn_ref::<js_sys::Error>() {
        let name: String = e.name().into();
        let message: String = e.message().into();
        return format!("{name}: {message}");
    }
    err.as_string().unwrap_or_else(|| format!("{err:?}"))
}

/// Returns the top-level core modules of a component binary.
pub fn core_modules(component: &[u8]) -> Result<Vec<&[u8]>, LifecycleFailure> {
    if component.len() < 8 || component[4..8] != COMPONENT_VERSION {
        return Err(instantiation_failed("The logic artifact is not a WebAssembly component."));
    }
    let mut modules = Vec::new();
    let mut offset = 8usize;
    while offset < component.len() {
        let id = component[offset];
        offset += 1;
        let mut len = 0usize;
        let mut shift = 0;
        loop {
            let byte = *component
                .get(offset)
                .ok_or_else(|| instantiation_failed("Truncated component section header."))?;
            offset += 1;
            len |= ((byte & 0x7f) as usize) << shift;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 28 {
                return Err(instantiation_failed("Invalid component section size."));
            }
        }
        let end = offset
            .checked_add(len)
            .filter(|end| *end <= component.len())
            .ok_or_else(|| instantiation_failed("Component section exceeds the binary."))?;
        // Nested components (wit-component emits them to re-export the typed interface) hold no
        // code of their own; the zero-import validator has already rejected any core imports.
        if id == CORE_MODULE_SECTION {
            modules.push(&component[offset..end]);
        }
        offset = end;
    }
    Ok(modules)
}

impl GameComponentSandboxFactory for BrowserComponentSandboxFactory {
    fn create_instance(
        &self,
        component_bytes: &[u8],
        profile: &ExecutionProfile,
    ) -> Result<Box<dyn GameComponentInstance>, LifecycleFailure> {
        WasmDeterministicValidator::validate(component_bytes)?;

        let modules = core_modules(component_bytes)?;
        let [module_bytes] = modules.as_slice() else {
            return Err(instantiation_failed(format!(
                "The browser sandbox needs a component with exactly one core module (found {}).",
                modules.len()
            )));
        };

        let module = WebAssembly::Module::new(&Uint8Array::from(*module_bytes).into())
            .map_err(|e| instantiation_failed(js_message(&e)))?;
        if WebAssembly::Module::imports(&module).length() != 0 {
            return Err(LifecycleFailure::new(
                "ForbiddenImport",
                "The game logic core module imports host functions; only zero-import components can run.",
            ));
        }
        let instance = WebAssembly::Instance::new(&module, &Object::new())
            .map_err(|e| instantiation_failed(js_message(&e)))?;
        let exports = instance.exports();

        let memory: WebAssembly::Memory = Reflect::get(&exports, &"memory".into())
            .ok()
            .and_then(|m| m.dyn_into().ok())
            .ok_or_else(|| instantiation_failed("The core module does not export its memory."))?;
        let realloc: Function = Reflect::get(&exports, &"cabi_realloc".into())
            .ok()
            .and_then(|f| f.dyn_into().ok())
            .ok_or_else(|| instantiation_failed("The core module does not export cabi_realloc."))?;
        for name in REQUIRED_EXPORTS {
            if !Reflect::get(&exports, &format!("{INTERFACE}#{name}").into())
                .is_ok_and(|f| f.is_function())
            {
                return Err(instantiation_failed(format!(
                    "The component does not export {INTERFACE}#{name}."
                )));
            }
        }

        Ok(Box::new(BrowserComponentInstance {
            exports,
            memory,
            realloc,
            profile: profile.clone(),
        }))
    }
}

const REQUIRED_EXPORTS: [&str; 10] = [
    "describe",
    "init-session",
    "apply-static-data",
    "remove-static-data",
    "step-next-event",
    "apply-command",
    "compute-state-hash",
    "export-state",
    "import-state",
    "migrate-state",
];

struct BrowserComponentInstance {
    exports: Object,
    memory: WebAssembly::Memory,
    realloc: Function,
    profile: ExecutionProfile,
}

struct Lowering<'a> {
    instance: &'a BrowserComponentInstance,
}

impl GuestMemory for Lowering<'_> {
    fn realloc(&mut self, align: usize, size: usize) -> Result<u32, AbiError> {
        let args = Array::of4(&0.into(), &0.into(), &(align as u32).into(), &(size as u32).into());
        let ptr = Reflect::apply(&self.instance.realloc, &JsValue::UNDEFINED, &args)
            .map_err(|e| AbiError(format!("cabi_realloc trapped: {}", js_message(&e))))?;
        let ptr = ptr.as_f64().ok_or_else(|| AbiError("cabi_realloc returned a non-number".into()))?
            as i32 as u32;
        if size > 0 && ptr as usize % align != 0 {
            return Err(AbiError(format!("cabi_realloc returned misaligned pointer {ptr}")));
        }
        Ok(ptr)
    }

    fn write(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), AbiError> {
        let view = self.instance.memory_view();
        let end = ptr as u64 + bytes.len() as u64;
        if end > view.length() as u64 {
            return Err(AbiError(format!("write of {} bytes at {ptr} is out of bounds", bytes.len())));
        }
        view.subarray(ptr, end as u32).copy_from(bytes);
        Ok(())
    }
}

fn abi_violation(message: impl Into<String>) -> ComponentTrapError {
    ComponentTrapError::new(CanonicalTrapCode::ComponentAbiViolation, message)
}

fn trap_from_js(err: &JsValue) -> ComponentTrapError {
    let msg = js_message(err);
    let lower = msg.to_ascii_lowercase();
    let code = if lower.contains("unreachable") {
        CanonicalTrapCode::Unreachable
    } else if lower.contains("call stack") || lower.contains("too much recursion") {
        CanonicalTrapCode::StackOverflow
    } else if lower.contains("divide by zero") || lower.contains("division by zero") {
        CanonicalTrapCode::IntegerDivideByZero
    } else if lower.contains("unrepresentable") || lower.contains("invalid conversion") {
        CanonicalTrapCode::BadConversionToInteger
    } else if lower.contains("integer overflow") {
        CanonicalTrapCode::IntegerOverflow
    } else if lower.contains("table") {
        CanonicalTrapCode::TableOutOfBounds
    } else if lower.contains("signature") || lower.contains("null function") || lower.contains("indirect call") {
        CanonicalTrapCode::IndirectCallFailure
    } else if lower.contains("out of bounds") || lower.contains("memory") {
        CanonicalTrapCode::MemoryOutOfBounds
    } else {
        CanonicalTrapCode::UnknownTrap
    };
    ComponentTrapError::new(code, msg)
}

fn to_js(v: CoreVal) -> JsValue {
    match v {
        CoreVal::I32(x) => x.into(),
        CoreVal::I64(x) => BigInt::from(x).into(),
        CoreVal::F32(x) => (x as f64).into(),
        CoreVal::F64(x) => x.into(),
    }
}

fn from_js(v: &JsValue, ty: CoreTy) -> Option<CoreVal> {
    Some(match ty {
        CoreTy::I32 => CoreVal::I32(v.as_f64()? as i32),
        CoreTy::I64 => CoreVal::I64(i64::try_from(v.clone().dyn_into::<BigInt>().ok()?).ok()?),
        CoreTy::F32 => CoreVal::F32(v.as_f64()? as f32),
        CoreTy::F64 => CoreVal::F64(v.as_f64()?),
    })
}

impl BrowserComponentInstance {
    fn memory_view(&self) -> Uint8Array {
        Uint8Array::new(&self.memory.buffer())
    }

    fn export(&self, name: &str) -> Option<Function> {
        Reflect::get(&self.exports, &name.into())
            .ok()
            .and_then(|f| f.dyn_into().ok())
    }

    fn check_memory_limit(&self) -> Result<(), ComponentTrapError> {
        let pages = self.memory_view().length() as usize / WASM_PAGE_SIZE_BYTES;
        if pages > self.profile.max_linear_memory_pages as usize {
            return Err(ComponentTrapError::new(
                CanonicalTrapCode::MemoryOutOfBounds,
                format!(
                    "Guest memory grew to {pages} pages, above the profile limit of {}.",
                    self.profile.max_linear_memory_pages
                ),
            ));
        }
        Ok(())
    }

    /// Calls `guest-logic#name`: lowers `params`, calls the core function, lifts the result
    /// and runs the function's `cabi_post_` cleanup.
    fn call(&mut self, name: &str, params: &[(Ty, Val)], result: &Ty) -> Result<Val, ComponentTrapError> {
        let export_name = format!("{INTERFACE}#{name}");
        let func = self
            .export(&export_name)
            .ok_or_else(|| abi_violation(format!("missing export {export_name}")))?;

        let param_tys: Vec<Ty> = params.iter().map(|(t, _)| t.clone()).collect();
        let mut lowering = Lowering { instance: self };
        let mut flat = Vec::new();
        let lowered = if abi::flatten_all(&param_tys).len() > abi::MAX_FLAT_PARAMS {
            let tuple = Ty::Record(param_tys);
            let values = Val::Record(params.iter().map(|(_, v)| v.clone()).collect());
            let mut buf = vec![0u8; abi::size(&tuple)];
            abi::store(&mut lowering, &tuple, &values, &mut buf, 0).and_then(|_| {
                let ptr = lowering.realloc(abi::alignment(&tuple), buf.len())?;
                lowering.write(ptr, &buf)?;
                flat.push(CoreVal::I32(ptr as i32));
                Ok(())
            })
        } else {
            params
                .iter()
                .try_for_each(|(t, v)| abi::lower_flat(&mut lowering, t, v, &mut flat))
        };
        lowered.map_err(|e| abi_violation(format!("lowering {name} arguments: {}", e.0)))?;

        let args: Array = flat.into_iter().map(to_js).collect();
        let raw = Reflect::apply(&func, &JsValue::UNDEFINED, &args).map_err(|e| trap_from_js(&e))?;
        self.check_memory_limit()?;

        let result_flat = abi::flatten_all(std::slice::from_ref(result));
        let lifted = if result_flat.len() > abi::MAX_FLAT_RESULTS {
            let ptr = raw
                .as_f64()
                .ok_or_else(|| abi_violation(format!("{name} did not return a result pointer")))?
                as i32 as u32;
            let view = self.memory_view();
            let mut reader = MemReader::new(view.length() as u64, |off, dst: &mut [u8]| {
                view.subarray(off, off + dst.len() as u32).copy_to(dst)
            });
            abi::load(&mut reader, result, ptr as u64)
        } else {
            from_js(&raw, result_flat[0])
                .ok_or_else(|| AbiError(format!("unexpected core result {raw:?}")))
                .and_then(|v| abi::lift_flat_single(result, v))
        }
        .map_err(|e| abi_violation(format!("lifting {name} result: {}", e.0)))?;

        if let Some(post) = self.export(&format!("cabi_post_{export_name}")) {
            post.call1(&JsValue::UNDEFINED, &raw)
                .map_err(|e| trap_from_js(&e))?;
        }
        Ok(lifted)
    }

    fn validator(&self) -> impl Fn(Vec<ValueNode>) -> Result<StructuredValue, String> {
        let max_nodes = self.profile.max_value_arena_nodes;
        move |nodes| StructuredValue::new_validated(nodes, max_nodes).map_err(|e| e.to_string())
    }

    fn call_schedule(
        &mut self,
        name: &str,
        params: &[(Ty, Val)],
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        let ty = Ty::result(Some(wit::event_schedule()), Some(wit::lifecycle_failure()));
        let v = self.call(name, params, &ty)?;
        let shape = || abi_violation(format!("{name} returned a malformed result"));
        Ok(match wit::result(v).map_err(|_| shape())? {
            Ok(s) => Ok(wit::from_schedule(s).map_err(|_| shape())?),
            Err(f) => Err(wit::from_failure(f).map_err(|_| shape())?),
        })
    }
}

fn lift_err(name: &str) -> impl Fn(wit::LiftError) -> ComponentTrapError + '_ {
    move |e| match e {
        wit::LiftError::Shape => abi_violation(format!("{name} returned a malformed result")),
        wit::LiftError::Invalid(msg) => abi_violation(msg),
    }
}

impl GameComponentInstance for BrowserComponentInstance {
    fn describe(&mut self) -> Result<ComponentDescriptor, ComponentTrapError> {
        let v = self.call("describe", &[], &wit::component_descriptor())?;
        wit::from_descriptor(v).map_err(|_| abi_violation("describe returned a malformed result"))
    }

    fn init_session(
        &mut self,
        config: &SessionInit,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.call_schedule("init-session", &[(wit::session_init(), wit::to_session_init(config))])
    }

    fn apply_static_data(
        &mut self,
        clock: LogicalClock,
        pack: &StaticDataPack,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.call_schedule(
            "apply-static-data",
            &[
                (wit::logical_clock(), wit::to_clock(clock)),
                (wit::static_data_pack(), wit::to_static_data_pack(pack)),
            ],
        )
    }

    fn remove_static_data(
        &mut self,
        clock: LogicalClock,
        namespace: &str,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.call_schedule(
            "remove-static-data",
            &[
                (wit::logical_clock(), wit::to_clock(clock)),
                (Ty::String, Val::String(namespace.to_string())),
            ],
        )
    }

    fn step_next_event(
        &mut self,
        tick: u64,
    ) -> Result<Result<TickOutcome, LifecycleFailure>, ComponentTrapError> {
        let name = "step-next-event";
        let ty = Ty::result(Some(wit::tick_outcome()), Some(wit::lifecycle_failure()));
        let v = self.call(name, &[(Ty::U64, Val::U64(tick))], &ty)?;
        let validate = self.validator();
        Ok(match wit::result(v).map_err(|_| lift_err(name)(wit::LiftError::Shape))? {
            Ok(out) => Ok(wit::from_tick_outcome(out, &validate).map_err(lift_err(name))?),
            Err(f) => Err(wit::from_failure(f).map_err(|_| lift_err(name)(wit::LiftError::Shape))?),
        })
    }

    fn apply_command(
        &mut self,
        cmd: &DomainCommand,
    ) -> Result<Result<CommandOutcome, DomainRejection>, ComponentTrapError> {
        let name = "apply-command";
        let ty = Ty::result(Some(wit::command_outcome()), Some(wit::domain_rejection()));
        let v = self.call(name, &[(wit::domain_command(), wit::to_domain_command(cmd))], &ty)?;
        let validate = self.validator();
        Ok(match wit::result(v).map_err(|_| lift_err(name)(wit::LiftError::Shape))? {
            Ok(out) => Ok(wit::from_command_outcome(out, &validate).map_err(lift_err(name))?),
            Err(rej) => Err(wit::from_rejection(rej, &validate).map_err(lift_err(name))?),
        })
    }

    fn compute_state_hash(&mut self) -> Result<Sha256Digest, ComponentTrapError> {
        let v = self.call("compute-state-hash", &[], &wit::digest())?;
        wit::from_digest(v).map_err(|_| abi_violation("compute-state-hash returned a malformed result"))
    }

    fn export_state(
        &mut self,
        tick: u64,
    ) -> Result<Result<GuestStateSnapshot, LifecycleFailure>, ComponentTrapError> {
        let name = "export-state";
        let ty = Ty::result(Some(wit::state_snapshot()), Some(wit::lifecycle_failure()));
        let v = self.call(name, &[(Ty::U64, Val::U64(tick))], &ty)?;
        let validate = self.validator();
        Ok(match wit::result(v).map_err(|_| lift_err(name)(wit::LiftError::Shape))? {
            Ok(s) => Ok(wit::from_snapshot(s, &validate).map_err(lift_err(name))?),
            Err(f) => Err(wit::from_failure(f).map_err(|_| lift_err(name)(wit::LiftError::Shape))?),
        })
    }

    fn import_state(
        &mut self,
        snapshot: &GuestStateSnapshot,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.call_schedule("import-state", &[(wit::state_snapshot(), wit::to_snapshot(snapshot))])
    }

    fn migrate_state(
        &mut self,
        clock: LogicalClock,
        from_logic_version: SemVer,
        prior_state: &GuestStateSnapshot,
        migration_params: &StructuredValue,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.call_schedule(
            "migrate-state",
            &[
                (wit::logical_clock(), wit::to_clock(clock)),
                (wit::semver(), wit::to_semver(from_logic_version)),
                (wit::state_snapshot(), wit::to_snapshot(prior_state)),
                (wit::structured_value(), wit::to_structured_value(migration_params)),
            ],
        )
    }
}
