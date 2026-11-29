namespace WasmGameQueue.Protocol;

/// <summary>
/// Discriminated result matching WIT <c>result&lt;TOk, TErr&gt;</c>.
/// </summary>
public readonly record struct GuestResult<TOk, TErr>
{
    public bool IsOk { get; }
    private readonly TOk? _ok;
    private readonly TErr? _err;

    private GuestResult(bool isOk, TOk? ok, TErr? err)
    {
        IsOk = isOk;
        _ok = ok;
        _err = err;
    }

    public TOk OkValue => IsOk ? _ok! : throw new InvalidOperationException("Result is Err, not Ok.");
    public TErr ErrValue => !IsOk ? _err! : throw new InvalidOperationException("Result is Ok, not Err.");

    public static GuestResult<TOk, TErr> Ok(TOk value) => new(true, value, default);
    public static GuestResult<TOk, TErr> Err(TErr error) => new(false, default, error);
}

/// <summary>
/// Matches WIT <c>record session-init</c>.
/// </summary>
public sealed record SessionInit(
    string SessionId,
    ulong InitialSeed,
    LogicalClock Clock,
    StructuredValue Params);

/// <summary>
/// Matches WIT <c>record static-data-pack</c>.
/// </summary>
public sealed record StaticDataPack(
    string Namespace,
    SemVer SchemaVersion,
    Sha256Digest ContentDigest,
    DataLoadMode Mode,
    StructuredValue Payload);

/// <summary>
/// Matches WIT <c>record domain-command</c>.
/// </summary>
public sealed record DomainCommand(
    LogicalClock Clock,
    string? ActorId,
    string CommandKind,
    StructuredValue Payload);

/// <summary>
/// Matches WIT <c>record domain-event</c>.
/// </summary>
public sealed record DomainEvent(
    string EventKind,
    StructuredValue Payload);

/// <summary>
/// Matches WIT <c>record command-outcome</c>.
/// </summary>
public sealed record CommandOutcome(
    StructuredValue Response,
    IReadOnlyList<DomainEvent> Events,
    EventSchedule Schedule);

/// <summary>
/// Matches WIT <c>record tick-outcome</c>.
/// </summary>
public sealed record TickOutcome(
    IReadOnlyList<DomainEvent> Events,
    EventSchedule Schedule);

/// <summary>
/// Matches WIT <c>record domain-rejection</c>.
/// </summary>
public sealed record DomainRejection(
    string Code,
    string Message,
    StructuredValue Details);

/// <summary>
/// Matches WIT <c>record lifecycle-failure</c>.
/// </summary>
public sealed record LifecycleFailure(
    string Code,
    string Message);

/// <summary>
/// Matches WIT <c>record state-snapshot</c>.
/// </summary>
public sealed record GuestStateSnapshot(
    SemVer SchemaVersion,
    ulong Tick,
    EventSchedule Schedule,
    Sha256Digest StateDigest,
    StructuredValue StructuredState,
    ReadOnlyMemory<byte> AuxiliaryBlob);

/// <summary>
/// Matches WIT <c>record component-descriptor</c>.
/// </summary>
public sealed record ComponentDescriptor(
    string GameId,
    SemVer LogicVersion,
    SemVer StateSchemaVersion);
