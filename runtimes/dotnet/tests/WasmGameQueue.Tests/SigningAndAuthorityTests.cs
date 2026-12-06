using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Authority;
using WasmGameQueue.Runtime.Sequencer;
using WasmGameQueue.Runtime.Wasmtime;
using Wasmtime;
using Xunit;

namespace WasmGameQueue.Tests;

public sealed class SigningAndAuthorityTests
{
    private const string Session = "authority-e2e";
    private const ulong T0 = 1_800_000_000_000;

    private static HmacKey Key(string id, byte fill) => new(id, Enumerable.Repeat(fill, 32).ToArray());

    private static string RepoFile(params string[] parts)
    {
        DirectoryInfo? dir = new(AppContext.BaseDirectory);
        while (dir is not null && !Directory.Exists(Path.Combine(dir.FullName, "runtimes", "rust")))
        {
            dir = dir.Parent;
        }
        Assert.NotNull(dir);
        return Path.Combine([dir.FullName, .. parts]);
    }

    private static SessionAnchor SampleAnchor() => new(
        "session-1",
        12,
        3600,
        Sha256Digest.Compute("state"u8),
        Sha256Digest.Compute("transcript"u8),
        Sha256Digest.Compute("snapshot"u8),
        "farmer",
        1_700_000_000_000,
        1_700_086_400_000);

    [Fact]
    public void SignedAnchor_MatchesRustCrossRuntimeVector()
    {
        var ring = new HmacKeyRing(Key("k1", 0x42));
        byte[] record = ring.SignAnchor(SampleAnchor());
        string expectedHex = File.ReadAllText(RepoFile("runtimes", "rust", "crates", "protocol", "tests", "vectors", "signed_anchor.hex")).Trim();
        Assert.Equal(expectedHex, Convert.ToHexStringLower(record));
        Assert.Equal(SampleAnchor(), ring.VerifyAnchor(record));
    }

    [Fact]
    public void SignedRecords_RejectTampering_WrongKind_UnknownKeys_AndRetiredKeys()
    {
        var ring = new HmacKeyRing(Key("k1", 1));
        byte[] record = ring.SignAnchor(SampleAnchor());
        record[^40] ^= 1;
        Assert.Equal(SignatureFailure.BadMac, Assert.Throws<SignatureException>(() => ring.VerifyAnchor(record)).Failure);

        byte[] catalog = ring.SignCatalog(CatalogSignature.ForManifest("game", "{}"u8, 5));
        Assert.Equal(SignatureFailure.WrongKind, Assert.Throws<SignatureException>(() => ring.VerifyAnchor(catalog)).Failure);

        var other = new HmacKeyRing(Key("k2", 2));
        Assert.Equal(SignatureFailure.UnknownKey, Assert.Throws<SignatureException>(() => other.VerifyAnchor(ring.SignAnchor(SampleAnchor()))).Failure);

        byte[] old = ring.SignAnchor(SampleAnchor());
        ring.RotateTo(Key("k2", 2));
        Assert.Equal("k2", ring.Verify(ring.SignAnchor(SampleAnchor())).KeyId);
        Assert.Equal(SampleAnchor(), ring.VerifyAnchor(old));
        Assert.False(ring.Retire("k2"));
        Assert.True(ring.Retire("k1"));
        Assert.Throws<SignatureException>(() => ring.VerifyAnchor(old));

        Assert.Throws<ArgumentException>(() => new HmacKey("k", new byte[31]));
    }

    private sealed class Client(QueueSequencer sequencer)
    {
        public QueueSequencer Sequencer { get; } = sequencer;
        public List<CommandEnvelope> Commands { get; } = [];

        public void Run(ulong tick, QueueCommandPayload command)
        {
            var env = new CommandEnvelope(Sequencer.ExpectedSequence, tick, command);
            Sequencer.ProcessCommand(env);
            Commands.Add(env);
        }

        public SegmentUpload Upload(byte[] anchorRecord, int from) => new(
            anchorRecord,
            Sequencer.ComputeCurrentStateDigest()!.Value,
            Sequencer.RollingTranscriptDigest,
            Commands.Skip(from).ToList());
    }

    private static readonly byte[] GuestComponent = Module.ConvertText(WasmtimeIntegrationTests.BuildRealGuestComponentWat());

    private static (ContentAddressedArtifactStore Store, Sha256Digest Logic) TrustedStore()
    {
        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog: true);
        Sha256Digest logic = store.RegisterLogicComponent(GuestComponent, markTrusted: true);
        return (store, logic);
    }

    private static QueueSequencer NewSequencer() =>
        new(TrustedStore().Store, new WasmtimeComponentSandboxFactory(), new QueueSequencerOptions { EmitStateHashEveryCommand = true });

    private static Client GenesisClient()
    {
        var client = new Client(NewSequencer());
        client.Run(0, new InitSessionCommand(Session, 777, ExecutionProfile.Default, StructuredValue.Empty));
        client.Run(0, new LoadLogicCommand(TrustedStore().Logic));
        client.Run(100, new DomainQueueCommand("p1", "queue-timer", StructuredValue.Empty));
        return client;
    }

    [Fact]
    public void Segments_ChainThroughSignedAnchorsAndServerCheckpoints()
    {
        var authority = new ValidationAuthority(new HmacKeyRing(Key("server-2026", 7)));
        (byte[] genesis, _) = authority.IssueGenesisAnchor(Session, "p1", T0);

        Client client = GenesisClient();
        SegmentValidation first = authority.ValidateSegment(NewSequencer(), client.Upload(genesis, 0), null, T0 + 1_000);
        Assert.True(first.IsAccepted, first.Receipt.RejectionMessage);
        ValidationReceipt receipt = authority.Keys.VerifyReceipt(first.ReceiptRecord);
        Assert.Equal(SignedRecords.Digest(genesis), receipt.AnchorDigest);
        Assert.Equal(SignedRecords.Digest(first.NextAnchorRecord!), receipt.NextAnchorDigest);

        // Segment 2 continues the same client run (crossing the scheduled timer at tick 350);
        // the server resumes from its checkpoint.
        int from = client.Commands.Count;
        client.Run(50_000, new DomainQueueCommand("p1", "ping", StructuredValue.Empty));
        client.Run(60_000, new AdvanceClockCommand());
        SegmentUpload upload = SegmentUpload.Decode(client.Upload(first.NextAnchorRecord!, from).Encode());
        SegmentValidation second = authority.ValidateSegment(NewSequencer(), upload, first.NextSnapshot, T0 + 2_000);
        Assert.True(second.IsAccepted, second.Receipt.RejectionMessage);
        Assert.Equal((ulong)from, second.Receipt.FirstSequence);
        Assert.Equal(client.Sequencer.RollingTranscriptDigest, second.Receipt.FinalTranscriptDigest);
        Assert.Single(second.Responses[0].ScheduledSteps);

        SegmentValidation missing = authority.ValidateSegment(NewSequencer(), upload, null, T0 + 2_000);
        Assert.Equal("AnchorSnapshotMissing", missing.Receipt.RejectionCode);
    }

    private static string Rejection(ValidationAuthority authority, SegmentUpload upload, ulong now)
    {
        SegmentValidation result = authority.ValidateSegment(NewSequencer(), upload, null, now);
        Assert.Equal(ValidationVerdict.Rejected, result.Receipt.Verdict);
        Assert.Null(result.NextAnchorRecord);
        authority.Keys.VerifyReceipt(result.ReceiptRecord);
        return result.Receipt.RejectionCode;
    }

    [Fact]
    public void TamperedOrUnauthorizedSegments_AreRejected()
    {
        var authority = new ValidationAuthority(
            new HmacKeyRing(Key("server-2026", 7)),
            new ValidationPolicy { Clock = new ClockEnvelope(1, 60) });
        (byte[] genesis, _) = authority.IssueGenesisAnchor(Session, "p1", T0);
        SegmentUpload honest = GenesisClient().Upload(genesis, 0);
        ulong now = T0 + 3_600_000;
        Assert.True(authority.ValidateSegment(NewSequencer(), honest, null, now).IsAccepted);

        Assert.Equal("StateMismatch", Rejection(authority, honest with { ClaimedStateDigest = honest.ClaimedTranscriptDigest }, now));

        var edited = honest.Commands.ToList();
        edited[2] = edited[2] with { Command = new DomainQueueCommand("p1", "ping", StructuredValue.Empty) };
        Assert.Equal("TranscriptMismatch", Rejection(authority, honest with { Commands = edited }, now));

        var rogue = new HmacKeyRing(Key("server-2026", 8));
        byte[] forged = rogue.SignAnchor(authority.Keys.VerifyAnchor(genesis));
        Assert.Equal("InvalidAnchorSignature", Rejection(authority, honest with { AnchorRecord = forged }, now));

        var impersonated = honest.Commands.ToList();
        impersonated[2] = impersonated[2] with { Command = new DomainQueueCommand("p2", "queue-timer", StructuredValue.Empty) };
        Assert.Equal("ActorMismatch", Rejection(authority, honest with { Commands = impersonated }, now));

        Assert.Equal("SequenceGap", Rejection(authority, honest with { Commands = honest.Commands.Where((_, i) => i != 1).ToList() }, now));

        var strict = new ValidationAuthority(new HmacKeyRing(Key("server-2026", 7)), new ValidationPolicy { Clock = new ClockEnvelope(1, 0) });
        (byte[] strictGenesis, _) = strict.IssueGenesisAnchor(Session, "p1", T0);
        Assert.Equal("ClockAheadOfWallTime", Rejection(strict, honest with { AnchorRecord = strictGenesis }, T0 + 5_000));

        var shortLived = new ValidationAuthority(new HmacKeyRing(Key("server-2026", 7)), new ValidationPolicy { AnchorTtlMs = 1_000 });
        (byte[] expiring, _) = shortLived.IssueGenesisAnchor(Session, "p1", T0);
        Assert.Equal("AnchorExpired", Rejection(shortLived, honest with { AnchorRecord = expiring }, T0 + 2_000));
    }

    [Fact]
    public void SignedCatalog_LoadsOnlyWithAMatchingSignature()
    {
        string dir = RepoFile("examples", "termfarm", "artifacts");
        byte[] manifest = File.ReadAllBytes(Path.Combine(dir, "catalog.json"));
        var ring = new HmacKeyRing(Key("server-2026", 7));
        byte[] signature = ArtifactCatalog.SignManifest(ring, manifest, T0);

        ArtifactCatalog Load(byte[] manifestBytes, HmacKeyRing keys) => ArtifactCatalog.LoadSigned(
            path => path switch
            {
                "catalog.json" => manifestBytes,
                "catalog.json.sig" => signature,
                _ => File.ReadAllBytes(Path.Combine(dir, path)),
            },
            keys);

        Assert.Equal("termfarm", Load(manifest, ring).GameId);
        Assert.Throws<InvalidDataException>(() => Load([.. manifest, (byte)'\n'], ring));
        Assert.Throws<SignatureException>(() => Load(manifest, new HmacKeyRing(Key("other", 9))));
    }
}
