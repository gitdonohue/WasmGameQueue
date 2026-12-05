using System.Reflection;
using System.Runtime.Loader;
using WasmGameQueue.Protocol;

namespace WasmGameQueue.Runtime.Sandbox;

/// <summary>
/// Debug-only <see cref="IGameComponentSandboxFactory"/> that ignores the component bytes and runs a guest
/// compiled as a regular .NET assembly, whose <paramref name="instanceTypeName"/> implements
/// <see cref="IGameComponentInstance"/> with a public parameterless constructor. Not sandboxed: no fuel or memory limits.
/// Guests typically keep their simulation in static fields, so every instance is loaded into its own collectible
/// <see cref="AssemblyLoadContext"/>; protocol and runtime assemblies are shared with the host.
/// </summary>
public sealed class InProcessGuestSandboxFactory(string guestAssemblyPath, string instanceTypeName) : IGameComponentSandboxFactory
{
    public GuestResult<IGameComponentInstance, LifecycleFailure> CreateInstance(
        ReadOnlySpan<byte> componentBytes,
        ExecutionProfile profile)
    {
        if (!File.Exists(guestAssemblyPath))
        {
            return GuestResult<IGameComponentInstance, LifecycleFailure>.Err(new LifecycleFailure(
                "InProcessGuestMissing", $"In-process guest assembly not found: {guestAssemblyPath}"));
        }

        var context = new GuestLoadContext();
        try
        {
            Assembly assembly = context.LoadFromAssemblyPath(guestAssemblyPath);
            Type type = assembly.GetType(instanceTypeName, throwOnError: true)!;
            var inner = (IGameComponentInstance)Activator.CreateInstance(type)!;
            return GuestResult<IGameComponentInstance, LifecycleFailure>.Ok(new IsolatedInstance(inner, context));
        }
        catch (Exception ex)
        {
            context.Unload();
            return GuestResult<IGameComponentInstance, LifecycleFailure>.Err(
                new LifecycleFailure("InProcessGuestLoadFailed", ex.Message));
        }
    }

    // Falls back to the default context for everything except the guest assembly itself,
    // so IGameComponentInstance and the protocol types are the host's own.
    private sealed class GuestLoadContext() : AssemblyLoadContext("wasm-game-queue-inprocess-guest", isCollectible: true)
    {
        protected override Assembly? Load(AssemblyName assemblyName) => null;
    }

    private sealed class IsolatedInstance(IGameComponentInstance inner, AssemblyLoadContext context) : IGameComponentInstance
    {
        public ComponentDescriptor Describe() => inner.Describe();
        public GuestResult<EventSchedule, LifecycleFailure> InitSession(SessionInit config) => inner.InitSession(config);
        public GuestResult<EventSchedule, LifecycleFailure> ApplyStaticData(LogicalClock clock, StaticDataPack pack) => inner.ApplyStaticData(clock, pack);
        public GuestResult<EventSchedule, LifecycleFailure> RemoveStaticData(LogicalClock clock, string @namespace) => inner.RemoveStaticData(clock, @namespace);
        public GuestResult<TickOutcome, LifecycleFailure> StepNextEvent(ulong tick) => inner.StepNextEvent(tick);
        public GuestResult<CommandOutcome, DomainRejection> ApplyCommand(DomainCommand command) => inner.ApplyCommand(command);
        public Sha256Digest ComputeStateHash() => inner.ComputeStateHash();
        public GuestResult<GuestStateSnapshot, LifecycleFailure> ExportState(ulong tick) => inner.ExportState(tick);
        public GuestResult<EventSchedule, LifecycleFailure> ImportState(GuestStateSnapshot snapshot) => inner.ImportState(snapshot);

        public GuestResult<EventSchedule, LifecycleFailure> MigrateState(
            LogicalClock clock, SemVer fromLogicVersion, GuestStateSnapshot priorState, StructuredValue migrationParams) =>
            inner.MigrateState(clock, fromLogicVersion, priorState, migrationParams);

        public void Dispose()
        {
            inner.Dispose();
            context.Unload();
        }
    }
}
