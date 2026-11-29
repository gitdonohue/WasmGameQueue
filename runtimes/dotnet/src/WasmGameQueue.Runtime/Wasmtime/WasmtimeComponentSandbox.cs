using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Sandbox;
using WasmGameQueue.Runtime.Validation;
using Wasmtime;
using Wasmtime.Components;

namespace WasmGameQueue.Runtime.Wasmtime;

/// <summary>
/// Production WebAssembly Component Model sandbox powered by <c>Wasmtime</c> with
/// Cranelift NaN canonicalization, zero ambient host imports, linear memory caps, and fuel metering.
/// </summary>
public sealed class WasmtimeComponentSandboxFactory : IGameComponentSandboxFactory
{
    public const string VersionedInterfaceName = "wasm-game-queue:core/guest-logic@0.1.0";
    public const string UnversionedInterfaceName = "wasm-game-queue:core/guest-logic";

    public GuestResult<IGameComponentInstance, LifecycleFailure> CreateInstance(
        ReadOnlySpan<byte> componentBytes,
        ExecutionProfile profile)
    {
        ArgumentNullException.ThrowIfNull(profile);

        if (!WasmDeterministicValidator.TryValidate(componentBytes, out LifecycleFailure? validationFailure))
        {
            return GuestResult<IGameComponentInstance, LifecycleFailure>.Err(validationFailure!);
        }

        Config? config = null;
        Engine? engine = null;
        Component? component = null;
        ComponentLinker? linker = null;
        Store? store = null;

        try
        {
            config = CreateDeterministicConfig(profile);
            engine = new Engine(config);
            component = Component.FromBytes(engine, componentBytes);

            // Zero-function-import linker: define only the empty pure-types WIT interface instance
            // (`wasm-game-queue:core/types@0.1.0`) emitted by `wit-component` for `use types.{...}`.
            // Any component requesting WASI or host function imports fails instantiation.
            linker = new ComponentLinker(engine);
            using (ComponentLinkerInstance root = linker.Root())
            {
                root.AddInstance("wasm-game-queue:core/types@0.1.0").Dispose();
                root.AddInstance("wasm-game-queue:core/types").Dispose();
            }

            store = new Store(engine);
            long maxMemoryBytes = (long)profile.MaxLinearMemoryPages * ExecutionProfile.WasmPageSizeBytes;
            store.SetLimits(
                memorySize: maxMemoryBytes,
                tableElements: profile.MaxTableElements,
                instances: 16,
                tables: 16,
                memories: 4);

            if (profile.FuelPerCall is ulong initialFuel)
            {
                store.Fuel = initialFuel;
            }

            ComponentInstance instance = linker.Instantiate(store, component);

            if (!WasmtimeComponentInstance.TryBindExports(
                    engine,
                    component,
                    linker,
                    store,
                    instance,
                    profile,
                    out WasmtimeComponentInstance? boundInstance,
                    out LifecycleFailure? bindFailure))
            {
                store.Dispose();
                linker.Dispose();
                component.Dispose();
                engine.Dispose();
                config.Dispose();
                return GuestResult<IGameComponentInstance, LifecycleFailure>.Err(bindFailure!);
            }

            config.Dispose();
            return GuestResult<IGameComponentInstance, LifecycleFailure>.Ok(boundInstance!);
        }
        catch (WasmtimeException ex)
        {
            store?.Dispose();
            linker?.Dispose();
            component?.Dispose();
            engine?.Dispose();
            config?.Dispose();

            return GuestResult<IGameComponentInstance, LifecycleFailure>.Err(
                new LifecycleFailure("ComponentInstantiationFailed", ex.Message));
        }
    }

    public static Config CreateDeterministicConfig(ExecutionProfile profile) =>
        new Config()
            .WithComponentModel(true)
            .WithCraneliftNaNCanonicalization(true)
            .WithWasmThreads(false)
            .WithRelaxedSIMD(false, false)
            .WithSIMD(profile.EnableSimd)
            .WithBulkMemory(true)
            .WithMultiValue(true)
            .WithReferenceTypes(true)
            .WithMaximumStackSize(profile.MaxWasmStackBytes)
            .WithFuelConsumption(profile.FuelPerCall.HasValue);

    internal static CanonicalTrapCode MapTrapCode(TrapCode code) => code switch
    {
        TrapCode.Unreachable => CanonicalTrapCode.Unreachable,
        TrapCode.MemoryOutOfBounds or TrapCode.StringOutOfBounds or TrapCode.ListOutOfBounds or TrapCode.ArrayOutOfBounds
            => CanonicalTrapCode.MemoryOutOfBounds,
        TrapCode.TableOutOfBounds => CanonicalTrapCode.TableOutOfBounds,
        TrapCode.StackOverflow => CanonicalTrapCode.StackOverflow,
        TrapCode.IntegerOverflow => CanonicalTrapCode.IntegerOverflow,
        TrapCode.IntegerDivisionByZero => CanonicalTrapCode.IntegerDivideByZero,
        TrapCode.BadConversionToInteger => CanonicalTrapCode.BadConversionToInteger,
        TrapCode.IndirectCallToNull or TrapCode.BadSignature => CanonicalTrapCode.IndirectCallFailure,
        TrapCode.OutOfFuel => CanonicalTrapCode.OutOfFuel,
        TrapCode.InvalidChar or TrapCode.InvalidDiscriminant or TrapCode.UnalignedPointer or TrapCode.CannotEnterComponent or TrapCode.CannotLeaveComponent
            => CanonicalTrapCode.ComponentAbiViolation,
        _ => CanonicalTrapCode.UnknownTrap,
    };
}

internal sealed class WasmtimeComponentInstance : IGameComponentInstance
{
    private readonly Engine _engine;
    private readonly Component _component;
    private readonly ComponentLinker _linker;
    private readonly Store _store;
    private readonly ExecutionProfile _profile;

    private readonly ComponentFunction _describe;
    private readonly ComponentFunction _initSession;
    private readonly ComponentFunction _applyStaticData;
    private readonly ComponentFunction _removeStaticData;
    private readonly ComponentFunction _stepNextEvent;
    private readonly ComponentFunction _applyCommand;
    private readonly ComponentFunction _computeStateHash;
    private readonly ComponentFunction _exportState;
    private readonly ComponentFunction _importState;
    private readonly ComponentFunction _migrateState;

    private bool _disposed;

    private WasmtimeComponentInstance(
        Engine engine,
        Component component,
        ComponentLinker linker,
        Store store,
        ExecutionProfile profile,
        ComponentFunction describe,
        ComponentFunction initSession,
        ComponentFunction applyStaticData,
        ComponentFunction removeStaticData,
        ComponentFunction stepNextEvent,
        ComponentFunction applyCommand,
        ComponentFunction computeStateHash,
        ComponentFunction exportState,
        ComponentFunction importState,
        ComponentFunction migrateState)
    {
        _engine = engine;
        _component = component;
        _linker = linker;
        _store = store;
        _profile = profile;
        _describe = describe;
        _initSession = initSession;
        _applyStaticData = applyStaticData;
        _removeStaticData = removeStaticData;
        _stepNextEvent = stepNextEvent;
        _applyCommand = applyCommand;
        _computeStateHash = computeStateHash;
        _exportState = exportState;
        _importState = importState;
        _migrateState = migrateState;
    }

    public static bool TryBindExports(
        Engine engine,
        Component component,
        ComponentLinker linker,
        Store store,
        ComponentInstance instance,
        ExecutionProfile profile,
        out WasmtimeComponentInstance? result,
        out LifecycleFailure? failure)
    {
        result = null;

        string? iface = instance.GetFunction(WasmtimeComponentSandboxFactory.VersionedInterfaceName, "describe") is not null
            ? WasmtimeComponentSandboxFactory.VersionedInterfaceName
            : instance.GetFunction(WasmtimeComponentSandboxFactory.UnversionedInterfaceName, "describe") is not null
                ? WasmtimeComponentSandboxFactory.UnversionedInterfaceName
                : null;

        if (iface is null)
        {
            failure = new LifecycleFailure(
                "MissingGuestLogicExport",
                $"Component does not export '{WasmtimeComponentSandboxFactory.VersionedInterfaceName}'.");
            return false;
        }

        ComponentFunction? describe = instance.GetFunction(iface, "describe");
        ComponentFunction? initSession = instance.GetFunction(iface, "init-session");
        ComponentFunction? applyStaticData = instance.GetFunction(iface, "apply-static-data");
        ComponentFunction? removeStaticData = instance.GetFunction(iface, "remove-static-data");
        ComponentFunction? stepNextEvent = instance.GetFunction(iface, "step-next-event");
        ComponentFunction? applyCommand = instance.GetFunction(iface, "apply-command");
        ComponentFunction? computeStateHash = instance.GetFunction(iface, "compute-state-hash");
        ComponentFunction? exportState = instance.GetFunction(iface, "export-state");
        ComponentFunction? importState = instance.GetFunction(iface, "import-state");
        ComponentFunction? migrateState = instance.GetFunction(iface, "migrate-state");

        if (describe is null || initSession is null || applyStaticData is null || removeStaticData is null ||
            stepNextEvent is null || applyCommand is null || computeStateHash is null || exportState is null ||
            importState is null || migrateState is null)
        {
            failure = new LifecycleFailure(
                "IncompleteGuestLogicExport",
                $"Component is missing one or more required functions on '{iface}'.");
            return false;
        }

        result = new WasmtimeComponentInstance(
            engine,
            component,
            linker,
            store,
            profile,
            describe,
            initSession,
            applyStaticData,
            removeStaticData,
            stepNextEvent,
            applyCommand,
            computeStateHash,
            exportState,
            importState,
            migrateState);
        failure = null;
        return true;
    }

    public ComponentDescriptor Describe()
    {
        ComponentValue val = InvokeExport(_describe, []);
        return WasmtimeComponentValueMapper.ToComponentDescriptor(val);
    }

    public GuestResult<EventSchedule, LifecycleFailure> InitSession(SessionInit config)
    {
        ComponentValue res = InvokeExport(_initSession, [WasmtimeComponentValueMapper.ToComponentValue(config)]);
        return res.IsOk
            ? GuestResult<EventSchedule, LifecycleFailure>.Ok(WasmtimeComponentValueMapper.ToEventSchedule(res.Payload!))
            : GuestResult<EventSchedule, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    public GuestResult<EventSchedule, LifecycleFailure> ApplyStaticData(LogicalClock clock, StaticDataPack pack)
    {
        ComponentValue res = InvokeExport(_applyStaticData, [
            WasmtimeComponentValueMapper.ToComponentValue(clock),
            WasmtimeComponentValueMapper.ToComponentValue(pack),
        ]);
        return res.IsOk
            ? GuestResult<EventSchedule, LifecycleFailure>.Ok(WasmtimeComponentValueMapper.ToEventSchedule(res.Payload!))
            : GuestResult<EventSchedule, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    public GuestResult<EventSchedule, LifecycleFailure> RemoveStaticData(LogicalClock clock, string @namespace)
    {
        ComponentValue res = InvokeExport(_removeStaticData, [
            WasmtimeComponentValueMapper.ToComponentValue(clock),
            ComponentValue.String(@namespace),
        ]);
        return res.IsOk
            ? GuestResult<EventSchedule, LifecycleFailure>.Ok(WasmtimeComponentValueMapper.ToEventSchedule(res.Payload!))
            : GuestResult<EventSchedule, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    public GuestResult<TickOutcome, LifecycleFailure> StepNextEvent(ulong tick)
    {
        ComponentValue res = InvokeExport(_stepNextEvent, [ComponentValue.U64(tick)]);
        return res.IsOk
            ? GuestResult<TickOutcome, LifecycleFailure>.Ok(
                WasmtimeComponentValueMapper.ToTickOutcome(res.Payload!, _profile.MaxValueArenaNodes))
            : GuestResult<TickOutcome, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    public GuestResult<CommandOutcome, DomainRejection> ApplyCommand(DomainCommand command)
    {
        ComponentValue res = InvokeExport(_applyCommand, [WasmtimeComponentValueMapper.ToComponentValue(command)]);
        return res.IsOk
            ? GuestResult<CommandOutcome, DomainRejection>.Ok(
                WasmtimeComponentValueMapper.ToCommandOutcome(res.Payload!, _profile.MaxValueArenaNodes))
            : GuestResult<CommandOutcome, DomainRejection>.Err(
                WasmtimeComponentValueMapper.ToDomainRejection(res.Payload!, _profile.MaxValueArenaNodes));
    }

    public Sha256Digest ComputeStateHash()
    {
        ComponentValue val = InvokeExport(_computeStateHash, []);
        return WasmtimeComponentValueMapper.ToSha256Digest(val);
    }

    public GuestResult<GuestStateSnapshot, LifecycleFailure> ExportState(ulong tick)
    {
        ComponentValue res = InvokeExport(_exportState, [ComponentValue.U64(tick)]);
        return res.IsOk
            ? GuestResult<GuestStateSnapshot, LifecycleFailure>.Ok(
                WasmtimeComponentValueMapper.ToGuestStateSnapshot(res.Payload!, _profile.MaxValueArenaNodes))
            : GuestResult<GuestStateSnapshot, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    public GuestResult<EventSchedule, LifecycleFailure> ImportState(GuestStateSnapshot snapshot)
    {
        ComponentValue res = InvokeExport(_importState, [WasmtimeComponentValueMapper.ToComponentValue(snapshot)]);
        return res.IsOk
            ? GuestResult<EventSchedule, LifecycleFailure>.Ok(WasmtimeComponentValueMapper.ToEventSchedule(res.Payload!))
            : GuestResult<EventSchedule, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    public GuestResult<EventSchedule, LifecycleFailure> MigrateState(
        LogicalClock clock,
        SemVer fromLogicVersion,
        GuestStateSnapshot priorState,
        StructuredValue migrationParams)
    {
        ComponentValue res = InvokeExport(_migrateState, [
            WasmtimeComponentValueMapper.ToComponentValue(clock),
            WasmtimeComponentValueMapper.ToComponentValue(fromLogicVersion),
            WasmtimeComponentValueMapper.ToComponentValue(priorState),
            WasmtimeComponentValueMapper.ToComponentValue(migrationParams),
        ]);
        return res.IsOk
            ? GuestResult<EventSchedule, LifecycleFailure>.Ok(WasmtimeComponentValueMapper.ToEventSchedule(res.Payload!))
            : GuestResult<EventSchedule, LifecycleFailure>.Err(WasmtimeComponentValueMapper.ToLifecycleFailure(res.Payload!));
    }

    private ComponentValue InvokeExport(ComponentFunction fn, ComponentValue[] args)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        if (_profile.FuelPerCall is ulong fuelAllowance)
        {
            _store.Fuel = fuelAllowance;
        }

        try
        {
            return fn.Call(args) ?? throw new ComponentTrapException(
                CanonicalTrapCode.ComponentAbiViolation,
                "Guest export unexpectedly returned void.");
        }
        catch (TrapException trap)
        {
            throw new ComponentTrapException(
                WasmtimeComponentSandboxFactory.MapTrapCode(trap.Type),
                trap.Message);
        }
        catch (WasmtimeException ex) when (ex.InnerException is TrapException innerTrap)
        {
            throw new ComponentTrapException(
                WasmtimeComponentSandboxFactory.MapTrapCode(innerTrap.Type),
                innerTrap.Message);
        }
        catch (WasmtimeException ex)
        {
            CanonicalTrapCode code = ClassifyWasmtimeExceptionMessage(ex.Message);
            throw new ComponentTrapException(code, ex.Message);
        }
        catch (StructuredValueValidationException ex)
        {
            throw new ComponentTrapException(CanonicalTrapCode.ComponentAbiViolation, ex.Message);
        }
    }

    private static CanonicalTrapCode ClassifyWasmtimeExceptionMessage(string message)
    {
        if (message.Contains("all fuel consumed", StringComparison.OrdinalIgnoreCase) ||
            message.Contains("out of fuel", StringComparison.OrdinalIgnoreCase))
        {
            return CanonicalTrapCode.OutOfFuel;
        }
        if (message.Contains("unreachable", StringComparison.OrdinalIgnoreCase))
        {
            return CanonicalTrapCode.Unreachable;
        }
        if (message.Contains("out of bounds memory", StringComparison.OrdinalIgnoreCase))
        {
            return CanonicalTrapCode.MemoryOutOfBounds;
        }
        if (message.Contains("call stack exhausted", StringComparison.OrdinalIgnoreCase))
        {
            return CanonicalTrapCode.StackOverflow;
        }
        if (message.Contains("integer divide by zero", StringComparison.OrdinalIgnoreCase))
        {
            return CanonicalTrapCode.IntegerDivideByZero;
        }
        if (message.Contains("integer overflow", StringComparison.OrdinalIgnoreCase))
        {
            return CanonicalTrapCode.IntegerOverflow;
        }
        return CanonicalTrapCode.UnknownTrap;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _store.Dispose();
        _linker.Dispose();
        _component.Dispose();
        _engine.Dispose();
    }
}
