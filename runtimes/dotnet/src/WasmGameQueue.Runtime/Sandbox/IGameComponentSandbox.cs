using WasmGameQueue.Protocol;

namespace WasmGameQueue.Runtime.Sandbox;

/// <summary>
/// Raised when guest WebAssembly execution traps (OOB memory, unreachable, fuel exhaustion, etc.).
/// </summary>
public sealed class ComponentTrapException(CanonicalTrapCode trapCode, string diagnosticMessage)
    : Exception(diagnosticMessage)
{
    public CanonicalTrapCode TrapCode { get; } = trapCode;
}

/// <summary>
/// Active, isolated WebAssembly Component instance implementing <c>wasm-game-queue:core/guest-logic@0.1.0</c>.
/// </summary>
public interface IGameComponentInstance : IDisposable
{
    ComponentDescriptor Describe();

    GuestResult<EventSchedule, LifecycleFailure> InitSession(SessionInit config);

    GuestResult<EventSchedule, LifecycleFailure> ApplyStaticData(LogicalClock clock, StaticDataPack pack);

    GuestResult<EventSchedule, LifecycleFailure> RemoveStaticData(LogicalClock clock, string @namespace);

    GuestResult<TickOutcome, LifecycleFailure> StepNextEvent(ulong tick);

    GuestResult<CommandOutcome, DomainRejection> ApplyCommand(DomainCommand command);

    Sha256Digest ComputeStateHash();

    GuestResult<GuestStateSnapshot, LifecycleFailure> ExportState(ulong tick);

    GuestResult<EventSchedule, LifecycleFailure> ImportState(GuestStateSnapshot snapshot);

    GuestResult<EventSchedule, LifecycleFailure> MigrateState(
        LogicalClock clock,
        SemVer fromLogicVersion,
        GuestStateSnapshot priorState,
        StructuredValue migrationParams);
}

/// <summary>
/// Validates and instantiates sandboxed <see cref="IGameComponentInstance"/> instances under an <see cref="ExecutionProfile"/>.
/// </summary>
public interface IGameComponentSandboxFactory
{
    GuestResult<IGameComponentInstance, LifecycleFailure> CreateInstance(
        ReadOnlySpan<byte> componentBytes,
        ExecutionProfile profile);
}
