using GameComponentWorld;
using GameComponentWorld.wit.Exports.wasmGameQueue.core.v0_1_0;
using P = WasmGameQueue.Protocol;
using W = GameComponentWorld.wit.Imports.wasmGameQueue.core.v0_1_0.ITypesImports;
using WasmGameQueue.Runtime.Sandbox;

namespace WasmGameQueue.Guest.InProcess;

/// <summary>
/// Runs a C# guest directly on the .NET runtime by calling <see cref="GuestLogicExportsImpl"/> and
/// converting between host protocol types and the wit-bindgen types, standing in for the Canonical ABI.
/// The guest keeps its state in static fields, so each instance must live in its own
/// <see cref="System.Runtime.Loader.AssemblyLoadContext"/>; load it with <c>WasmGameQueue.Runtime.Sandbox.InProcessGuestSandboxFactory</c>.
/// </summary>
public sealed class InProcessGuestInstance : IGameComponentInstance
{
    public P.ComponentDescriptor Describe() => Call(() => FromWit(GuestLogicExportsImpl.Describe()));

    public P.GuestResult<P.EventSchedule, P.LifecycleFailure> InitSession(P.SessionInit config) =>
        Call(() => Schedule(GuestLogicExportsImpl.InitSession(new W.SessionInit(
            config.SessionId, config.InitialSeed, ToWit(config.Clock), ToWit(config.Params)))));

    public P.GuestResult<P.EventSchedule, P.LifecycleFailure> ApplyStaticData(P.LogicalClock clock, P.StaticDataPack pack) =>
        Call(() => Schedule(GuestLogicExportsImpl.ApplyStaticData(ToWit(clock), new W.StaticDataPack(
            pack.Namespace,
            ToWit(pack.SchemaVersion),
            ToWit(pack.ContentDigest),
            pack.Mode == P.DataLoadMode.Overlay ? W.DataLoadMode.OVERLAY : W.DataLoadMode.REPLACE_ALL,
            ToWit(pack.Payload)))));

    public P.GuestResult<P.EventSchedule, P.LifecycleFailure> RemoveStaticData(P.LogicalClock clock, string @namespace) =>
        Call(() => Schedule(GuestLogicExportsImpl.RemoveStaticData(ToWit(clock), @namespace)));

    public P.GuestResult<P.TickOutcome, P.LifecycleFailure> StepNextEvent(ulong tick) =>
        Call(() =>
        {
            Result<W.TickOutcome, W.LifecycleFailure> r = GuestLogicExportsImpl.StepNextEvent(tick);
            return r.IsOk
                ? P.GuestResult<P.TickOutcome, P.LifecycleFailure>.Ok(
                    new P.TickOutcome(r.AsOk.events.Select(FromWit).ToArray(), FromWit(r.AsOk.schedule)))
                : P.GuestResult<P.TickOutcome, P.LifecycleFailure>.Err(FromWit(r.AsErr));
        });

    public P.GuestResult<P.CommandOutcome, P.DomainRejection> ApplyCommand(P.DomainCommand command) =>
        Call(() =>
        {
            Result<W.CommandOutcome, W.DomainRejection> r = GuestLogicExportsImpl.ApplyCommand(new W.DomainCommand(
                ToWit(command.Clock), command.ActorId, command.CommandKind, ToWit(command.Payload)));
            if (r.IsOk)
            {
                W.CommandOutcome ok = r.AsOk;
                return P.GuestResult<P.CommandOutcome, P.DomainRejection>.Ok(new P.CommandOutcome(
                    FromWit(ok.response), ok.events.Select(FromWit).ToArray(), FromWit(ok.schedule)));
            }
            W.DomainRejection rej = r.AsErr;
            return P.GuestResult<P.CommandOutcome, P.DomainRejection>.Err(
                new P.DomainRejection(rej.code, rej.message, FromWit(rej.details)));
        });

    public P.Sha256Digest ComputeStateHash() => Call(() => FromWit(GuestLogicExportsImpl.ComputeStateHash()));

    public P.GuestResult<P.GuestStateSnapshot, P.LifecycleFailure> ExportState(ulong tick) =>
        Call(() =>
        {
            Result<W.StateSnapshot, W.LifecycleFailure> r = GuestLogicExportsImpl.ExportState(tick);
            return r.IsOk
                ? P.GuestResult<P.GuestStateSnapshot, P.LifecycleFailure>.Ok(FromWit(r.AsOk))
                : P.GuestResult<P.GuestStateSnapshot, P.LifecycleFailure>.Err(FromWit(r.AsErr));
        });

    public P.GuestResult<P.EventSchedule, P.LifecycleFailure> ImportState(P.GuestStateSnapshot snapshot) =>
        Call(() => Schedule(GuestLogicExportsImpl.ImportState(ToWit(snapshot))));

    public P.GuestResult<P.EventSchedule, P.LifecycleFailure> MigrateState(
        P.LogicalClock clock,
        P.SemVer fromLogicVersion,
        P.GuestStateSnapshot priorState,
        P.StructuredValue migrationParams) =>
        Call(() => Schedule(GuestLogicExportsImpl.MigrateState(
            ToWit(clock), ToWit(fromLogicVersion), ToWit(priorState), ToWit(migrationParams))));

    public void Dispose()
    {
    }

    /// <summary>
    /// An unhandled guest exception traps the WASM component; surface it the same way.
    /// The debugger still breaks on the original exception when it is thrown.
    /// </summary>
    private static T Call<T>(Func<T> call)
    {
        try
        {
            return call();
        }
        catch (Exception ex) when (ex is not ComponentTrapException)
        {
            throw new ComponentTrapException(P.CanonicalTrapCode.Unreachable, $"In-process guest threw: {ex}");
        }
    }

    private static P.GuestResult<P.EventSchedule, P.LifecycleFailure> Schedule(Result<W.EventSchedule, W.LifecycleFailure> r) =>
        r.IsOk
            ? P.GuestResult<P.EventSchedule, P.LifecycleFailure>.Ok(FromWit(r.AsOk))
            : P.GuestResult<P.EventSchedule, P.LifecycleFailure>.Err(FromWit(r.AsErr));

    // --- host -> guest ---

    private static W.LogicalClock ToWit(P.LogicalClock c) => new(c.Tick, c.Sequence);
    private static W.Semver ToWit(P.SemVer v) => new(v.Major, v.Minor, v.Patch);
    private static W.Sha256Digest ToWit(P.Sha256Digest d) => new(d.W0, d.W1, d.W2, d.W3);

    private static W.EventSchedule ToWit(P.EventSchedule s) =>
        s.IsScheduled ? W.EventSchedule.AfterTicks(s.DeltaTicks) : W.EventSchedule.NoneScheduled();

    private static W.StateSnapshot ToWit(P.GuestStateSnapshot s) =>
        new(ToWit(s.SchemaVersion), s.Tick, ToWit(s.Schedule), ToWit(s.StateDigest),
            ToWit(s.StructuredState), s.AuxiliaryBlob.ToArray());

    private static W.StructuredValue ToWit(P.StructuredValue value)
    {
        var nodes = new List<W.ValueNode>(value.Nodes.Count);
        foreach (P.ValueNode node in value.Nodes)
        {
            nodes.Add(node.Kind switch
            {
                P.ValueNodeKind.Scalar => W.ValueNode.Scalar(ToWit(node.AsScalar())),
                P.ValueNodeKind.Sequence => W.ValueNode.Sequence(node.AsSequence().ToArray()),
                P.ValueNodeKind.Mapping => W.ValueNode.Mapping(
                    node.AsMapping().ToArray().Select(e => new W.FieldEntry(e.Key, e.NodeIndex)).ToList()),
                P.ValueNodeKind.Tagged => W.ValueNode.Tagged(
                    new W.TaggedEntry(node.AsTagged().Tag, node.AsTagged().PayloadIndex)),
                _ => throw new InvalidOperationException($"Unknown value node kind {node.Kind}."),
            });
        }
        return new W.StructuredValue(nodes);
    }

    private static W.ScalarValue ToWit(P.ScalarValue s) => s.Kind switch
    {
        P.ScalarKind.NoneVal => W.ScalarValue.NoneVal(),
        P.ScalarKind.BoolVal => W.ScalarValue.BoolVal(s.AsBool()),
        P.ScalarKind.S32Val => W.ScalarValue.S32Val(s.AsS32()),
        P.ScalarKind.S64Val => W.ScalarValue.S64Val(s.AsS64()),
        P.ScalarKind.U32Val => W.ScalarValue.U32Val(s.AsU32()),
        P.ScalarKind.U64Val => W.ScalarValue.U64Val(s.AsU64()),
        P.ScalarKind.F32Val => W.ScalarValue.F32Val(s.AsF32()),
        P.ScalarKind.F64Val => W.ScalarValue.F64Val(s.AsF64()),
        P.ScalarKind.StrVal => W.ScalarValue.StrVal(s.AsStr()),
        P.ScalarKind.BytesVal => W.ScalarValue.BytesVal(s.AsBytes().ToArray()),
        _ => throw new InvalidOperationException($"Unknown scalar kind {s.Kind}."),
    };

    // --- guest -> host ---

    private static P.SemVer FromWit(W.Semver v) => new(v.major, v.minor, v.patch);
    private static P.Sha256Digest FromWit(W.Sha256Digest d) => new(d.w0, d.w1, d.w2, d.w3);
    private static P.LifecycleFailure FromWit(W.LifecycleFailure f) => new(f.code, f.message);
    private static P.DomainEvent FromWit(W.DomainEvent e) => new(e.eventKind, FromWit(e.payload));

    private static P.ComponentDescriptor FromWit(W.ComponentDescriptor d) =>
        new(d.gameId, FromWit(d.logicVersion), FromWit(d.stateSchemaVersion));

    private static P.EventSchedule FromWit(W.EventSchedule s) =>
        s.Tag == W.EventSchedule.Tags.AfterTicks ? P.EventSchedule.AfterTicks(s.AsAfterTicks) : P.EventSchedule.NoneScheduled;

    private static P.GuestStateSnapshot FromWit(W.StateSnapshot s) =>
        new(FromWit(s.schemaVersion), s.tick, FromWit(s.schedule), FromWit(s.stateDigest),
            FromWit(s.structuredState), s.auxiliaryBlob ?? []);

    // Validated like values lifted out of the sandbox, so non-canonical guest output fails the same way.
    private static P.StructuredValue FromWit(W.StructuredValue value)
    {
        if (value.nodes is null || value.nodes.Count == 0)
        {
            return P.StructuredValue.Empty;
        }

        var nodes = new P.ValueNode[value.nodes.Count];
        for (int i = 0; i < nodes.Length; i++)
        {
            W.ValueNode node = value.nodes[i];
            nodes[i] = node.Tag switch
            {
                W.ValueNode.Tags.Scalar => P.ValueNode.Scalar(FromWit(node.AsScalar)),
                W.ValueNode.Tags.Sequence => P.ValueNode.Sequence(node.AsSequence),
                W.ValueNode.Tags.Mapping => P.ValueNode.Mapping(
                    node.AsMapping.Select(e => new P.FieldEntry(e.key, e.nodeIndex))),
                W.ValueNode.Tags.Tagged => P.ValueNode.Tagged(node.AsTagged.tag, node.AsTagged.payloadIndex),
                _ => throw new InvalidOperationException($"Unknown value node tag {node.Tag}."),
            };
        }
        return new P.StructuredValue(nodes);
    }

    private static P.ScalarValue FromWit(W.ScalarValue s) => s.Tag switch
    {
        W.ScalarValue.Tags.NoneVal => P.ScalarValue.None(),
        W.ScalarValue.Tags.BoolVal => P.ScalarValue.Bool(s.AsBoolVal),
        W.ScalarValue.Tags.S32Val => P.ScalarValue.S32(s.AsS32Val),
        W.ScalarValue.Tags.S64Val => P.ScalarValue.S64(s.AsS64Val),
        W.ScalarValue.Tags.U32Val => P.ScalarValue.U32(s.AsU32Val),
        W.ScalarValue.Tags.U64Val => P.ScalarValue.U64(s.AsU64Val),
        W.ScalarValue.Tags.F32Val => P.ScalarValue.F32(s.AsF32Val),
        W.ScalarValue.Tags.F64Val => P.ScalarValue.F64(s.AsF64Val),
        W.ScalarValue.Tags.StrVal => P.ScalarValue.Str(s.AsStrVal),
        W.ScalarValue.Tags.BytesVal => P.ScalarValue.Bytes(s.AsBytesVal),
        _ => throw new InvalidOperationException($"Unknown scalar tag {s.Tag}."),
    };
}
