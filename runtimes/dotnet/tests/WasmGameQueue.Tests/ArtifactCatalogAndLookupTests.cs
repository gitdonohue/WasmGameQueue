using System.Text;
using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Sandbox;
using WasmGameQueue.Runtime.Sequencer;
using Xunit;

namespace WasmGameQueue.Tests;

public sealed class ArtifactCatalogAndLookupTests
{
    [Fact]
    public void ArtifactCatalog_LoadFromDirectory_VerifiesDigestsAndSupportsNamespaceLookup()
    {
        string tempDir = CreateTempCatalogFixture(
            out byte[] wasmBytes,
            out StructuredValue economyPack,
            out StructuredValue baseItemsPack,
            out StructuredValue eventOverlayPack);

        try
        {
            ArtifactCatalog catalog = ArtifactCatalog.LoadFromDirectory(tempDir);

            Assert.Equal("sample-game", catalog.GameId);
            Assert.Equal(CanonicalHasher.HashWasmBytes(wasmBytes), catalog.Logic.Digest);
            Assert.Equal(2, catalog.BootstrapPacks.Count);
            Assert.Single(catalog.LiveOpsOverlays);
            Assert.Equal(3, catalog.AllStaticDataPacks.Count);

            // Namespace lookup API on ArtifactCatalog (sorted in UTF-8 order)
            Assert.Equal(["game.economy", "game.items"], catalog.GetNamespaces());
            Assert.True(catalog.HasNamespace("game.items"));
            Assert.False(catalog.HasNamespace("game.unknown"));

            IReadOnlyList<CatalogStaticDataPack> allItemPacks = catalog.GetStaticDataPacks("game.items");
            Assert.Equal(2, allItemPacks.Count);
            Assert.Equal("items-base", allItemPacks[0].Id);
            Assert.Equal(DataLoadMode.ReplaceAll, allItemPacks[0].Mode);
            Assert.Equal("winter-event", allItemPacks[1].Id);
            Assert.Equal(DataLoadMode.Overlay, allItemPacks[1].Mode);

            Assert.Single(catalog.GetBootstrapPacks("game.items"));
            Assert.Single(catalog.GetLiveOpsOverlays("game.items"));
            Assert.Empty(catalog.GetLiveOpsOverlays("game.economy"));

            // Metadata (both top-level string fields and nested metadata object)
            CatalogStaticDataPack? overlay = catalog.FindOverlayById("winter-event");
            Assert.NotNull(overlay);
            Assert.Equal("Winter Event", overlay!.GetMetadata("title"));
            Assert.Equal("season-2", overlay.GetMetadata("season"));
            Assert.Equal("fallback", overlay.GetMetadata("missing", "fallback"));

            // Store registration & bundle export
            ContentAddressedArtifactStore store = catalog.CreateArtifactStore();
            Assert.True(store.TryResolveLogicComponent(catalog.Logic.Digest, out ReadOnlyMemory<byte> resolvedWasm, out _));
            Assert.Equal(wasmBytes, resolvedWasm.ToArray());

            Assert.True(store.TryResolveStaticData(CanonicalHasher.HashStructuredValue(economyPack), out StructuredValue resolvedEcon, out _));
            Assert.Equal(economyPack, resolvedEcon);
            Assert.True(store.TryResolveStaticData(CanonicalHasher.HashStructuredValue(baseItemsPack), out StructuredValue resolvedItems, out _));
            Assert.Equal(baseItemsPack, resolvedItems);
            Assert.True(store.TryResolveStaticData(CanonicalHasher.HashStructuredValue(eventOverlayPack), out StructuredValue resolvedOverlay, out _));
            Assert.Equal(eventOverlayPack, resolvedOverlay);

            Assert.Equal(4, catalog.BuildBundledArtifacts().Count);
            Assert.Equal(2, catalog.CreateBootstrapStaticDataCommands().Count);
        }
        finally
        {
            Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public async Task ArtifactCatalog_LoadAsync_SupportsCustomFetcher()
    {
        byte[] wasmBytes = "async-wasm-component"u8.ToArray();
        StructuredValue econ = StructuredValueBuilder.Map(("gold", StructuredValueBuilder.U32(500))).Build();
        byte[] econBytes = WireCodec.EncodeStructuredValuePayload(econ);

        string manifestJson = $$"""
            {
              "gameId": "async-game",
              "logic": {
                "file": "logic.wasm",
                "sha256": "{{CanonicalHasher.HashWasmBytes(wasmBytes).ToHex()}}"
              },
              "bootstrapPacks": [
                {
                  "id": "econ",
                  "namespace": "econ.v1",
                  "schemaVersion": "1.2.3",
                  "mode": "replace-all",
                  "file": "packs/econ.wgqv",
                  "sha256": "{{CanonicalHasher.HashStructuredValue(econ).ToHex()}}"
                }
              ]
            }
            """;

        var files = new Dictionary<string, byte[]>(StringComparer.Ordinal)
        {
            ["catalog.json"] = Encoding.UTF8.GetBytes(manifestJson),
            ["logic.wasm"] = wasmBytes,
            ["packs/econ.wgqv"] = econBytes,
        };

        ArtifactCatalog catalog = await ArtifactCatalog.LoadAsync(
            (path, ct) => Task.FromResult(files[path]),
            cancellationToken: CancellationToken.None);

        Assert.Equal("async-game", catalog.GameId);
        Assert.Equal(new SemVer(1, 2, 3), catalog.FindPackById("econ")!.SchemaVersion);
        Assert.Empty(catalog.LiveOpsOverlays);
        Assert.Equal(["econ.v1"], catalog.GetNamespaces());
    }

    [Fact]
    public void ArtifactCatalog_RejectsTamperedArtifacts_AndPathTraversal()
    {
        string tempDir = CreateTempCatalogFixture(out _, out _, out _, out _);
        try
        {
            // 1. Tamper with a static data file -> must fail SHA-256 verification
            string itemsPath = Path.Combine(tempDir, "data", "items.wgqv");
            StructuredValue forged = StructuredValueBuilder.Map(("tampered", StructuredValueBuilder.Bool(true))).Build();
            File.WriteAllBytes(itemsPath, WireCodec.EncodeStructuredValuePayload(forged));

            var digestEx = Assert.Throws<InvalidDataException>(() => ArtifactCatalog.LoadFromDirectory(tempDir));
            Assert.Contains("digest mismatch", digestEx.Message, StringComparison.OrdinalIgnoreCase);

            // 2. Write a manifest attempting directory traversal outside root
            string escapeManifest = $$"""
                {
                  "gameId": "bad",
                  "logic": {
                    "file": "../outside.wasm",
                    "sha256": "{{Sha256Digest.Zero.ToHex()}}"
                  }
                }
                """;
            File.WriteAllText(Path.Combine(tempDir, "escape.json"), escapeManifest);

            var pathEx = Assert.Throws<InvalidDataException>(() =>
                ArtifactCatalog.LoadFromDirectory(tempDir, manifestFileName: "escape.json"));
            Assert.Contains("escapes root directory", pathEx.Message, StringComparison.OrdinalIgnoreCase);
        }
        finally
        {
            Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void QueueSequencer_NamespaceLookupApi_TracksReplaceOverlayRemoveAndSnapshotRestore()
    {
        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog: true);
        var sandbox = new NoOpStaticDataSandboxFactory();

        Sha256Digest logicDigest = store.RegisterLogicComponent("noop-logic"u8.ToArray(), markTrusted: true);
        StructuredValue econV1 = StructuredValueBuilder.Map(("starting_coins", StructuredValueBuilder.U32(100))).Build();
        StructuredValue itemsBase = StructuredValueBuilder.Map(("tier", StructuredValueBuilder.U32(1))).Build();
        StructuredValue itemsOverlay = StructuredValueBuilder.Map(("bonus", StructuredValueBuilder.U32(5))).Build();
        StructuredValue itemsReplace = StructuredValueBuilder.Map(("tier", StructuredValueBuilder.U32(2))).Build();

        Sha256Digest econV1Digest = store.RegisterStaticData(econV1, markTrusted: true);
        Sha256Digest itemsBaseDigest = store.RegisterStaticData(itemsBase, markTrusted: true);
        Sha256Digest itemsOverlayDigest = store.RegisterStaticData(itemsOverlay, markTrusted: true);
        Sha256Digest itemsReplaceDigest = store.RegisterStaticData(itemsReplace, markTrusted: true);

        Sha256Digest snapshotDigest;
        using (var seq = new QueueSequencer(store, sandbox))
        {
            Assert.Empty(seq.GetActiveStaticDataNamespaces());
            Assert.False(seq.HasStaticDataNamespace("game.items"));
            Assert.False(seq.TryGetStaticDataPacks("game.items", out _));
            Assert.False(seq.TryGetLatestStaticData("game.items", out _));

            seq.ProcessQueue([
                new(0, 0, new InitSessionCommand("ns-lookup-01", 1UL, ExecutionProfile.Default, StructuredValue.Empty)),
                new(1, 0, new LoadLogicCommand(logicDigest)),
                new(2, 0, new LoadStaticDataCommand("game.items", new SemVer(1, 0, 0), itemsBaseDigest, DataLoadMode.ReplaceAll)),
                new(3, 0, new LoadStaticDataCommand("game.economy", new SemVer(1, 0, 0), econV1Digest, DataLoadMode.ReplaceAll)),
                new(4, 10, new LoadStaticDataCommand("game.items", new SemVer(1, 1, 0), itemsOverlayDigest, DataLoadMode.Overlay)),
            ]);

            // Pure host-side reads must never mutate sequence or rolling transcript hash
            ulong seqBeforeReads = seq.ExpectedSequence;
            Sha256Digest transcriptBeforeReads = seq.RollingTranscriptDigest;

            Assert.Equal(["game.economy", "game.items"], seq.GetActiveStaticDataNamespaces());
            Assert.True(seq.HasStaticDataNamespace("game.items"));

            Assert.True(seq.TryGetStaticDataPacks("game.items", out IReadOnlyList<StaticDataPack> itemChain));
            Assert.Equal(2, itemChain.Count);
            Assert.Equal(DataLoadMode.ReplaceAll, itemChain[0].Mode);
            Assert.Equal(itemsBase, itemChain[0].Payload);
            Assert.Equal(DataLoadMode.Overlay, itemChain[1].Mode);
            Assert.Equal(itemsOverlay, itemChain[1].Payload);

            Assert.True(seq.TryGetLatestStaticData("game.items", out StaticDataPack? latestItemPack));
            Assert.NotNull(latestItemPack);
            Assert.Equal(itemsOverlayDigest, latestItemPack!.ContentDigest);
            Assert.Equal(itemsOverlay, latestItemPack.Payload);

            Assert.Equal(seqBeforeReads, seq.ExpectedSequence);
            Assert.Equal(transcriptBeforeReads, seq.RollingTranscriptDigest);

            // Snapshot captures active namespace bindings
            ResponseEnvelope snapResp = seq.ProcessCommand(new CommandEnvelope(5, 10, new CreateSnapshotCommand()));
            snapshotDigest = ((ControlAckPayload)snapResp.Payload).SnapshotDigest!.Value;

            // ReplaceAll clears prior overlay history for game.items
            seq.ProcessCommand(new CommandEnvelope(
                6, 20, new LoadStaticDataCommand("game.items", new SemVer(2, 0, 0), itemsReplaceDigest, DataLoadMode.ReplaceAll)));
            IReadOnlyList<StaticDataPack> replaced = seq.GetStaticDataPacks("game.items");
            Assert.Single(replaced);
            Assert.Equal(itemsReplace, replaced[0].Payload);

            // RemoveStaticData unbinds the namespace completely
            seq.ProcessCommand(new CommandEnvelope(7, 30, new RemoveStaticDataCommand("game.economy")));
            Assert.False(seq.HasStaticDataNamespace("game.economy"));
            Assert.Empty(seq.GetStaticDataPacks("game.economy"));
            Assert.Equal(["game.items"], seq.GetActiveStaticDataNamespaces());
        }

        // Restoring the snapshot into a fresh sequencer restores the pre-replace namespace chain
        using var restored = new QueueSequencer(store, sandbox);
        ResponseEnvelope restoreResp = restored.ProcessCommand(new CommandEnvelope(0, 10, new RestoreSnapshotCommand(snapshotDigest)));
        Assert.Equal(OutcomeStatus.Applied, restoreResp.Status);
        Assert.Equal(["game.economy", "game.items"], restored.GetActiveStaticDataNamespaces());
        Assert.Equal(2, restored.GetStaticDataPacks("game.items").Count);
        Assert.Equal(itemsOverlay, restored.GetStaticDataPacks("game.items")[1].Payload);
    }

    private static string CreateTempCatalogFixture(
        out byte[] wasmBytes,
        out StructuredValue economyPack,
        out StructuredValue baseItemsPack,
        out StructuredValue eventOverlayPack)
    {
        string tempDir = Path.Combine(Path.GetTempPath(), "opencode", $"wgq-catalog-test-{Guid.NewGuid():N}");
        Directory.CreateDirectory(Path.Combine(tempDir, "data"));

        wasmBytes = "fixture-wasm-bytes"u8.ToArray();
        File.WriteAllBytes(Path.Combine(tempDir, "game_logic.wasm"), wasmBytes);

        economyPack = StructuredValueBuilder.Map(
            ("starting_coins", StructuredValueBuilder.U32(150))).Build();
        baseItemsPack = StructuredValueBuilder.Map(
            ("items", StructuredValueBuilder.Sequence(StructuredValueBuilder.Str("sword")))).Build();
        eventOverlayPack = StructuredValueBuilder.Map(
            ("items", StructuredValueBuilder.Sequence(StructuredValueBuilder.Str("frost_sword")))).Build();

        byte[] econBytes = WireCodec.EncodeStructuredValuePayload(economyPack);
        byte[] itemsBytes = WireCodec.EncodeStructuredValuePayload(baseItemsPack);
        byte[] overlayBytes = WireCodec.EncodeStructuredValuePayload(eventOverlayPack);

        File.WriteAllBytes(Path.Combine(tempDir, "data", "economy.wgqv"), econBytes);
        File.WriteAllBytes(Path.Combine(tempDir, "data", "items.wgqv"), itemsBytes);
        File.WriteAllBytes(Path.Combine(tempDir, "data", "winter.wgqv"), overlayBytes);

        string catalogJson = $$"""
            {
              "gameId": "sample-game",
              "logic": {
                "file": "game_logic.wasm",
                "sha256": "{{CanonicalHasher.HashWasmBytes(wasmBytes).ToHex()}}"
              },
              "bootstrapPacks": [
                {
                  "id": "economy-base",
                  "title": "Economy",
                  "namespace": "game.economy",
                  "schemaVersion": "1.0.0",
                  "mode": "replace-all",
                  "file": "data/economy.wgqv",
                  "sha256": "{{CanonicalHasher.HashStructuredValue(economyPack).ToHex()}}"
                },
                {
                  "id": "items-base",
                  "title": "Base Items",
                  "namespace": "game.items",
                  "schemaVersion": "1.0.0",
                  "mode": "replace-all",
                  "file": "data/items.wgqv",
                  "sha256": "{{CanonicalHasher.HashStructuredValue(baseItemsPack).ToHex()}}"
                }
              ],
              "liveOpsOverlays": [
                {
                  "id": "winter-event",
                  "title": "Winter Event",
                  "metadata": {
                    "season": "season-2"
                  },
                  "namespace": "game.items",
                  "schemaVersion": "1.1.0",
                  "mode": "overlay",
                  "file": "data/winter.wgqv",
                  "sha256": "{{CanonicalHasher.HashStructuredValue(eventOverlayPack).ToHex()}}"
                }
              ]
            }
            """;

        File.WriteAllText(Path.Combine(tempDir, "catalog.json"), catalogJson);
        return tempDir;
    }

    private sealed class NoOpStaticDataSandboxFactory : IGameComponentSandboxFactory
    {
        public GuestResult<IGameComponentInstance, LifecycleFailure> CreateInstance(
            ReadOnlySpan<byte> wasmComponentBytes,
            ExecutionProfile profile) =>
            GuestResult<IGameComponentInstance, LifecycleFailure>.Ok(new NoOpInstance());

        private sealed class NoOpInstance : IGameComponentInstance
        {
            private readonly SortedDictionary<string, List<Sha256Digest>> _packsByNamespace =
                new(Comparer<string>.Create(StructuredValue.CompareUtf8Keys));

            public ComponentDescriptor Describe() => new("test", new SemVer(1, 0, 0), new SemVer(1, 0, 0));

            public GuestResult<EventSchedule, LifecycleFailure> InitSession(SessionInit config) =>
                GuestResult<EventSchedule, LifecycleFailure>.Ok(EventSchedule.NoneScheduled);

            public GuestResult<EventSchedule, LifecycleFailure> ApplyStaticData(LogicalClock clock, StaticDataPack pack)
            {
                if (pack.Mode == DataLoadMode.ReplaceAll || !_packsByNamespace.TryGetValue(pack.Namespace, out List<Sha256Digest>? list))
                {
                    list = [];
                    _packsByNamespace[pack.Namespace] = list;
                }
                list.Add(pack.ContentDigest);
                return GuestResult<EventSchedule, LifecycleFailure>.Ok(EventSchedule.NoneScheduled);
            }

            public GuestResult<EventSchedule, LifecycleFailure> RemoveStaticData(LogicalClock clock, string @namespace)
            {
                _packsByNamespace.Remove(@namespace);
                return GuestResult<EventSchedule, LifecycleFailure>.Ok(EventSchedule.NoneScheduled);
            }

            public GuestResult<TickOutcome, LifecycleFailure> StepNextEvent(ulong tick) =>
                GuestResult<TickOutcome, LifecycleFailure>.Ok(new TickOutcome([], EventSchedule.NoneScheduled));

            public GuestResult<CommandOutcome, DomainRejection> ApplyCommand(DomainCommand command) =>
                GuestResult<CommandOutcome, DomainRejection>.Ok(new CommandOutcome(StructuredValue.Empty, [], EventSchedule.NoneScheduled));

            public Sha256Digest ComputeStateHash()
            {
                var w = new DeterministicBinaryWriter();
                w.WriteU32((uint)_packsByNamespace.Count);
                foreach ((string ns, List<Sha256Digest> digests) in _packsByNamespace)
                {
                    w.WriteString(ns);
                    w.WriteU32((uint)digests.Count);
                    foreach (Sha256Digest d in digests) w.WriteDigest(d);
                }
                return Sha256Digest.Compute(w.WrittenSpan);
            }

            public GuestResult<GuestStateSnapshot, LifecycleFailure> ExportState(ulong tick) =>
                GuestResult<GuestStateSnapshot, LifecycleFailure>.Ok(new GuestStateSnapshot(
                    new SemVer(1, 0, 0),
                    tick,
                    EventSchedule.NoneScheduled,
                    ComputeStateHash(),
                    StructuredValue.Empty,
                    ReadOnlyMemory<byte>.Empty));

            public GuestResult<EventSchedule, LifecycleFailure> ImportState(GuestStateSnapshot snapshot) =>
                GuestResult<EventSchedule, LifecycleFailure>.Ok(snapshot.Schedule);

            public GuestResult<EventSchedule, LifecycleFailure> MigrateState(
                LogicalClock clock,
                SemVer fromLogicVersion,
                GuestStateSnapshot priorState,
                StructuredValue migrationParams) =>
                GuestResult<EventSchedule, LifecycleFailure>.Ok(priorState.Schedule);

            public void Dispose() { }
        }
    }
}
