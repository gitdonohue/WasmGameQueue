namespace WasmGameQueue.Protocol;

/// <summary>
/// Discriminant tag for commands in an Input Command Queue (<c>WGQI</c>).
/// </summary>
public enum QueueCommandKind : byte
{
    InitSession = 1,
    LoadLogic = 2,
    LoadStaticData = 3,
    RemoveStaticData = 4,
    DomainCommand = 5,
    AdvanceClock = 6,
    UpgradeLogic = 7,
    CreateSnapshot = 8,
    RestoreSnapshot = 9,
    AssertStateHash = 10,
}

/// <summary>
/// Base type for the ten host/domain command variants in <c>WGQI</c>.
/// </summary>
public abstract record QueueCommandPayload(QueueCommandKind Kind);

public sealed record InitSessionCommand(
    string SessionId,
    ulong InitialSeed,
    ExecutionProfile Profile,
    StructuredValue Params) : QueueCommandPayload(QueueCommandKind.InitSession);

public sealed record LoadLogicCommand(
    Sha256Digest LogicDigest) : QueueCommandPayload(QueueCommandKind.LoadLogic);

public sealed record LoadStaticDataCommand(
    string Namespace,
    SemVer SchemaVersion,
    Sha256Digest ContentDigest,
    DataLoadMode Mode) : QueueCommandPayload(QueueCommandKind.LoadStaticData);

public sealed record RemoveStaticDataCommand(
    string Namespace) : QueueCommandPayload(QueueCommandKind.RemoveStaticData);

public sealed record DomainQueueCommand(
    string? ActorId,
    string CommandKind,
    StructuredValue Payload) : QueueCommandPayload(QueueCommandKind.DomainCommand);

public sealed record AdvanceClockCommand() : QueueCommandPayload(QueueCommandKind.AdvanceClock);

public sealed record UpgradeLogicCommand(
    Sha256Digest TargetLogicDigest,
    StructuredValue MigrationParams) : QueueCommandPayload(QueueCommandKind.UpgradeLogic);

public sealed record CreateSnapshotCommand() : QueueCommandPayload(QueueCommandKind.CreateSnapshot);

public sealed record RestoreSnapshotCommand(
    Sha256Digest SnapshotDigest) : QueueCommandPayload(QueueCommandKind.RestoreSnapshot);

public sealed record AssertStateHashCommand(
    Sha256Digest ExpectedStateDigest) : QueueCommandPayload(QueueCommandKind.AssertStateHash);

/// <summary>
/// Input Command Queue (<c>WGQI</c>) record.
/// </summary>
public sealed record CommandEnvelope(
    ulong Sequence,
    ulong LogicalTick,
    QueueCommandPayload Command);

/// <summary>
/// Batch of autonomous domain events emitted by <c>step-next-event</c> at <see cref="Tick"/>.
/// </summary>
public sealed record ScheduledEventStep(
    ulong Tick,
    IReadOnlyList<DomainEvent> Events);

/// <summary>
/// Runtime-independent trap classification hashed in <c>WGQO</c> fault envelopes.
/// </summary>
public enum CanonicalTrapCode : byte
{
    Unreachable = 1,
    MemoryOutOfBounds = 2,
    TableOutOfBounds = 3,
    StackOverflow = 4,
    IntegerOverflow = 5,
    IntegerDivideByZero = 6,
    BadConversionToInteger = 7,
    IndirectCallFailure = 8,
    OutOfFuel = 9,
    ComponentAbiViolation = 10,
    UnknownTrap = 255,
}

/// <summary>
/// Outcome status of a processed <see cref="CommandEnvelope"/>.
/// </summary>
public enum OutcomeStatus : byte
{
    Applied = 1,
    DomainRejected = 2,
    LifecycleFault = 3,
    TrapFault = 4,
}

/// <summary>
/// Discriminant for <see cref="ResponsePayload"/>.
/// </summary>
public enum ResponsePayloadKind : byte
{
    ControlAck = 1,
    DomainApplied = 2,
    DomainRejected = 3,
    LifecycleFault = 4,
    TrapFault = 5,
}

public abstract record ResponsePayload(ResponsePayloadKind PayloadKind);

public sealed record ControlAckPayload(
    QueueCommandKind AcknowledgedCommand,
    ComponentDescriptor? Component = null,
    Sha256Digest? SnapshotDigest = null) : ResponsePayload(ResponsePayloadKind.ControlAck);

public sealed record DomainAppliedPayload(
    StructuredValue Response,
    IReadOnlyList<DomainEvent> Events) : ResponsePayload(ResponsePayloadKind.DomainApplied);

public sealed record DomainRejectedPayload(
    DomainRejection Rejection) : ResponsePayload(ResponsePayloadKind.DomainRejected);

public sealed record LifecycleFaultPayload(
    LifecycleFailure Failure,
    ulong FaultTick) : ResponsePayload(ResponsePayloadKind.LifecycleFault);

public sealed record TrapFaultPayload(
    CanonicalTrapCode TrapCode,
    ulong FaultTick) : ResponsePayload(ResponsePayloadKind.TrapFault);

/// <summary>
/// Output Response Queue (<c>WGQO</c>) record strictly 1:1 correlated with <see cref="CommandEnvelope.Sequence"/>.
/// </summary>
public sealed record ResponseEnvelope(
    ulong Sequence,
    ulong LogicalTick,
    IReadOnlyList<ScheduledEventStep> ScheduledSteps,
    OutcomeStatus Status,
    ResponsePayload Payload,
    ulong? NextEventTick,
    Sha256Digest? PostStateDigest,
    Sha256Digest RollingTranscriptDigest);

/// <summary>
/// Entry in the ordered active static data manifest persisted inside snapshots.
/// </summary>
public sealed record StaticDataBindingEntry(
    string Namespace,
    SemVer SchemaVersion,
    DataLoadMode Mode,
    Sha256Digest ContentDigest);

/// <summary>
/// Self-describing State Snapshot (<c>WGQS</c>) envelope.
/// </summary>
public sealed record SnapshotEnvelope(
    string SessionId,
    ulong Sequence,
    ulong LogicalTick,
    ulong? NextEventTick,
    ExecutionProfile ExecutionProfile,
    Sha256Digest RollingTranscriptDigest,
    Sha256Digest LogicDigest,
    SemVer LogicVersion,
    IReadOnlyList<StaticDataBindingEntry> StaticDataManifest,
    GuestStateSnapshot GuestSnapshot,
    Sha256Digest SnapshotDigest);

/// <summary>
/// Kind of inline artifact bundled in a self-contained <c>WGQI</c> replay archive.
/// </summary>
public enum BundledArtifactKind : byte
{
    WasmComponent = 1,
    StaticDataValue = 2,
    Snapshot = 3,
}

/// <summary>
/// Content-addressed artifact entry inside a self-contained <c>WGQI</c> archive.
/// </summary>
public sealed record BundledArtifact(
    BundledArtifactKind Kind,
    Sha256Digest Digest,
    ReadOnlyMemory<byte> PayloadBytes);
