using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Sequencer;

namespace WasmGameQueue.Runtime.Authority;

/// <summary>
/// Bounds the logical clock of an uploaded segment by real elapsed time, so offline play cannot run
/// faster than the wall clock allows (speed hacks, time travel).
/// </summary>
/// <param name="TicksPerSecond">Logical ticks per real second of the game (TermFarm: 1).</param>
/// <param name="SkewToleranceTicks">Extra ticks tolerated beyond the elapsed wall time.</param>
public sealed record ClockEnvelope(ulong TicksPerSecond, ulong SkewToleranceTicks);

public sealed record ValidationPolicy
{
    /// <summary>Lifetime of anchors issued by the authority (<c>null</c>: no expiry).</summary>
    public ulong? AnchorTtlMs { get; init; } = 30UL * 24 * 60 * 60 * 1000;

    public ClockEnvelope? Clock { get; init; }

    public int MaxCommandsPerSegment { get; init; } = 1_000_000;

    public static ValidationPolicy Default { get; } = new();
}

/// <summary>Result of <see cref="ValidationAuthority.ValidateSegment"/>.</summary>
public sealed record SegmentValidation(
    byte[] ReceiptRecord,
    ValidationReceipt Receipt,
    byte[]? NextAnchorRecord,
    SessionAnchor? NextAnchor,
    SnapshotEnvelope? NextSnapshot,
    IReadOnlyList<ResponseEnvelope> Responses)
{
    public bool IsAccepted => Receipt.IsAccepted;
}

/// <summary>
/// Validation server authority holding the HMAC key ring: issues signed session anchors, replays
/// uploaded offline segments against them and signs the verdict. Stateless apart from the keys: the
/// caller stores checkpoints (<see cref="SegmentValidation.NextSnapshot"/>) and passes the one an
/// anchor names back in. Mirrors the Rust <c>ValidationAuthority</c>.
/// </summary>
public sealed class ValidationAuthority(HmacKeyRing keys, ValidationPolicy? policy = null)
{
    public HmacKeyRing Keys { get; } = keys ?? throw new ArgumentNullException(nameof(keys));
    public ValidationPolicy Policy { get; } = policy ?? ValidationPolicy.Default;

    private sealed class RejectedException(string code, string message) : Exception(message)
    {
        public string Code { get; } = code;
    }

    private ulong? Expiry(ulong nowUnixMs) =>
        Policy.AnchorTtlMs is ulong ttl ? SaturatingAdd(nowUnixMs, ttl) : null;

    private static ulong SaturatingAdd(ulong a, ulong b) => ulong.MaxValue - a < b ? ulong.MaxValue : a + b;

    /// <summary>
    /// Signs the anchor a brand-new session starts from. <paramref name="principal"/> is the
    /// authenticated player every domain command must name as its actor (<c>null</c>: not checked).
    /// </summary>
    public (byte[] Record, SessionAnchor Anchor) IssueGenesisAnchor(string sessionId, string? principal, ulong nowUnixMs)
    {
        SessionAnchor anchor = SessionAnchor.Genesis(sessionId, principal, nowUnixMs) with { ExpiresAtUnixMs = Expiry(nowUnixMs) };
        return (Keys.SignAnchor(anchor), anchor);
    }

    /// <summary>
    /// Replays <paramref name="upload"/> on <paramref name="sequencer"/> (a fresh, Unbound sequencer over
    /// the server's trusted artifact store, created with the same <see cref="QueueSequencerOptions"/> as the
    /// client) and signs the verdict. For a non-genesis anchor, pass the checkpoint it names.
    /// </summary>
    public SegmentValidation ValidateSegment(
        QueueSequencer sequencer,
        SegmentUpload upload,
        SnapshotEnvelope? anchorSnapshot,
        ulong nowUnixMs)
    {
        ArgumentNullException.ThrowIfNull(sequencer);
        ArgumentNullException.ThrowIfNull(upload);
        Sha256Digest anchorDigest = SignedRecords.Digest(upload.AnchorRecord);
        var responses = new List<ResponseEnvelope>();

        SessionAnchor anchor;
        try
        {
            anchor = Keys.VerifyAnchor(upload.AnchorRecord);
        }
        catch (SignatureException ex)
        {
            ulong first = upload.Commands.Count > 0 ? upload.Commands[0].Sequence : 0;
            return Rejected(string.Empty, anchorDigest, first, 0, Sha256Digest.Zero, "InvalidAnchorSignature", ex.Message, responses, nowUnixMs);
        }

        ulong firstSequence = upload.Commands.Count > 0 ? upload.Commands[0].Sequence : anchor.NextSequence;
        SnapshotEnvelope snapshot;
        try
        {
            snapshot = Replay(sequencer, anchor, upload, anchorSnapshot, nowUnixMs, responses);
        }
        catch (RejectedException ex)
        {
            ulong finalTick = Math.Max(sequencer.CurrentTick, anchor.AnchorTick);
            Sha256Digest transcript = sequencer.State == SequencerState.Unbound ? anchor.TranscriptDigest : sequencer.RollingTranscriptDigest;
            return Rejected(anchor.SessionId, anchorDigest, firstSequence, finalTick, transcript, ex.Code, ex.Message, responses, nowUnixMs);
        }

        Sha256Digest finalState = snapshot.GuestSnapshot.StateDigest;
        var nextAnchor = new SessionAnchor(
            anchor.SessionId,
            snapshot.Sequence,
            snapshot.LogicalTick,
            finalState,
            snapshot.RollingTranscriptDigest,
            snapshot.SnapshotDigest,
            anchor.Principal,
            nowUnixMs,
            Expiry(nowUnixMs));
        byte[] nextAnchorRecord = Keys.SignAnchor(nextAnchor);
        var receipt = new ValidationReceipt(
            anchor.SessionId,
            anchorDigest,
            firstSequence,
            snapshot.Sequence,
            snapshot.LogicalTick,
            ValidationVerdict.Accepted,
            string.Empty,
            string.Empty,
            finalState,
            snapshot.RollingTranscriptDigest,
            SignedRecords.Digest(nextAnchorRecord),
            nowUnixMs);
        return new SegmentValidation(Keys.SignReceipt(receipt), receipt, nextAnchorRecord, nextAnchor, snapshot, responses);
    }

    private SegmentValidation Rejected(
        string sessionId,
        Sha256Digest anchorDigest,
        ulong firstSequence,
        ulong finalTick,
        Sha256Digest finalTranscript,
        string code,
        string message,
        IReadOnlyList<ResponseEnvelope> responses,
        ulong nowUnixMs)
    {
        var receipt = new ValidationReceipt(
            sessionId,
            anchorDigest,
            firstSequence,
            firstSequence,
            finalTick,
            ValidationVerdict.Rejected,
            code,
            message,
            null,
            finalTranscript,
            null,
            nowUnixMs);
        return new SegmentValidation(Keys.SignReceipt(receipt), receipt, null, null, null, responses);
    }

    private SnapshotEnvelope Replay(
        QueueSequencer sequencer,
        SessionAnchor anchor,
        SegmentUpload upload,
        SnapshotEnvelope? anchorSnapshot,
        ulong nowUnixMs,
        List<ResponseEnvelope> responses)
    {
        if (anchor.ExpiresAtUnixMs is ulong expires && nowUnixMs > expires)
        {
            throw new RejectedException("AnchorExpired", $"Anchor expired at {expires} ms.");
        }
        if (sequencer.State != SequencerState.Unbound)
        {
            throw new RejectedException("ServerMisconfigured", "ValidateSegment needs a fresh sequencer.");
        }
        CheckPolicy(anchor, upload.Commands, nowUnixMs);

        if (anchor.SnapshotDigest is not Sha256Digest expected)
        {
            if (upload.Commands.Count == 0 ||
                upload.Commands[0].Command is not InitSessionCommand init ||
                init.SessionId != anchor.SessionId)
            {
                throw new RejectedException("GenesisMustInitSession", $"A genesis segment must start with InitSession(\"{anchor.SessionId}\").");
            }
        }
        else if (anchorSnapshot is null)
        {
            throw new RejectedException("AnchorSnapshotMissing", $"Checkpoint {expected} is not available.");
        }
        else
        {
            bool matches = anchorSnapshot.SnapshotDigest == expected &&
                anchorSnapshot.SessionId == anchor.SessionId &&
                anchorSnapshot.Sequence == anchor.NextSequence &&
                anchorSnapshot.LogicalTick == anchor.AnchorTick &&
                anchorSnapshot.RollingTranscriptDigest == anchor.TranscriptDigest &&
                anchorSnapshot.GuestSnapshot.StateDigest == anchor.StateDigest;
            if (!matches)
            {
                throw new RejectedException("AnchorSnapshotMismatch", "The checkpoint does not match the anchor.");
            }
            if (!sequencer.TryResumeFromSnapshot(anchorSnapshot, out _, out LifecycleFailure? failure))
            {
                throw new RejectedException("AnchorRestoreFailed", $"{failure.Code}: {failure.Message}");
            }
        }

        foreach (CommandEnvelope cmd in upload.Commands)
        {
            ResponseEnvelope response = sequencer.ProcessCommand(cmd);
            responses.Add(response);
            if (response.Status is OutcomeStatus.LifecycleFault or OutcomeStatus.TrapFault ||
                sequencer.State == SequencerState.Faulted)
            {
                throw new RejectedException("ReplayFault", $"Command #{cmd.Sequence} faulted during server replay.");
            }
        }

        if (sequencer.SessionId != anchor.SessionId)
        {
            throw new RejectedException("SessionMismatch", "The segment did not continue the anchored session.");
        }
        if (sequencer.State != SequencerState.Active)
        {
            throw new RejectedException("SegmentIncomplete", "The segment did not reach an Active session.");
        }

        if (!sequencer.TryCaptureSnapshot(out SnapshotEnvelope? snapshot, out LifecycleFailure? captureFailure))
        {
            throw new RejectedException("CheckpointFailed", $"{captureFailure.Code}: {captureFailure.Message}");
        }
        if (snapshot.RollingTranscriptDigest != upload.ClaimedTranscriptDigest)
        {
            throw new RejectedException(
                "TranscriptMismatch",
                $"Client transcript {upload.ClaimedTranscriptDigest} != server transcript {snapshot.RollingTranscriptDigest}.");
        }
        if (snapshot.GuestSnapshot.StateDigest != upload.ClaimedStateDigest)
        {
            throw new RejectedException(
                "StateMismatch",
                $"Client state {upload.ClaimedStateDigest} != server state {snapshot.GuestSnapshot.StateDigest}.");
        }
        return snapshot;
    }

    private void CheckPolicy(SessionAnchor anchor, IReadOnlyList<CommandEnvelope> commands, ulong nowUnixMs)
    {
        if (commands.Count > Policy.MaxCommandsPerSegment)
        {
            throw new RejectedException("SegmentTooLarge", $"{commands.Count} commands exceed the limit of {Policy.MaxCommandsPerSegment}.");
        }

        ulong? maxTick = null;
        if (Policy.Clock is ClockEnvelope clock)
        {
            ulong elapsedMs = nowUnixMs > anchor.IssuedAtUnixMs ? nowUnixMs - anchor.IssuedAtUnixMs : 0;
            var elapsedTicks = (ulong)UInt128.Min((UInt128)elapsedMs * clock.TicksPerSecond / 1000, ulong.MaxValue);
            maxTick = SaturatingAdd(SaturatingAdd(anchor.AnchorTick, elapsedTicks), clock.SkewToleranceTicks);
        }

        for (int i = 0; i < commands.Count; i++)
        {
            CommandEnvelope cmd = commands[i];
            ulong expectedSequence = anchor.NextSequence + (ulong)i;
            if (cmd.Sequence != expectedSequence)
            {
                throw new RejectedException("SequenceGap", $"Expected command #{expectedSequence}, found #{cmd.Sequence}.");
            }
            if (cmd.LogicalTick < anchor.AnchorTick)
            {
                throw new RejectedException(
                    "ClockBeforeAnchor",
                    $"Command #{cmd.Sequence} at tick {cmd.LogicalTick} precedes the anchor tick {anchor.AnchorTick}.");
            }
            if (maxTick is ulong max && cmd.LogicalTick > max)
            {
                throw new RejectedException(
                    "ClockAheadOfWallTime",
                    $"Command #{cmd.Sequence} at tick {cmd.LogicalTick} is past the allowed tick {max}.");
            }

            switch (cmd.Command)
            {
                case InitSessionCommand when !(anchor.IsGenesis && i == 0):
                    throw new RejectedException("ForbiddenCommand", $"Command #{cmd.Sequence} re-initializes the session.");
                case RestoreSnapshotCommand:
                    throw new RejectedException("ForbiddenCommand", $"Command #{cmd.Sequence} restores a client snapshot.");
                case DomainQueueCommand domain when anchor.Principal is not null && domain.ActorId != anchor.Principal:
                    throw new RejectedException(
                        "ActorMismatch",
                        $"Command #{cmd.Sequence} acts as '{domain.ActorId}', not the session principal.");
            }
        }
    }
}
