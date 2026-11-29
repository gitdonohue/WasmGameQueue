using System.Text.Json;
using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;

namespace TermFarm.Client;

/// <summary>
/// A content-addressed static data pack built by the Rust <c>examples/termfarm/gamelogic</c> workspace
/// and verified against <c>artifacts/catalog.json</c>.
/// </summary>
public sealed record StaticDataPackArtifact(
    string Id,
    string Title,
    string Icon,
    string AppliedMessage,
    string Namespace,
    SemVer SchemaVersion,
    DataLoadMode Mode,
    string RelativeFile,
    Sha256Digest Digest,
    ReadOnlyMemory<byte> EncodedPayloadBytes,
    StructuredValue Payload);

/// <summary>
/// Loads and cryptographically verifies the prebuilt Rust WASM logic component and canonical
/// static data packs emitted into <c>examples/termfarm/artifacts/</c> by <c>gamelogic/</c>.
/// Zero game balance data is authored in .NET.
/// </summary>
public sealed class TermFarmCatalog
{
    public string GameId { get; }
    public ReadOnlyMemory<byte> LogicWasmBytes { get; }
    public Sha256Digest LogicDigest { get; }
    public IReadOnlyList<StaticDataPackArtifact> BootstrapPacks { get; }
    public IReadOnlyList<StaticDataPackArtifact> LiveOpsOverlays { get; }

    public IEnumerable<StaticDataPackArtifact> AllStaticDataPacks =>
        BootstrapPacks.Concat(LiveOpsOverlays);

    private TermFarmCatalog(
        string gameId,
        ReadOnlyMemory<byte> logicWasmBytes,
        Sha256Digest logicDigest,
        IReadOnlyList<StaticDataPackArtifact> bootstrapPacks,
        IReadOnlyList<StaticDataPackArtifact> liveOpsOverlays)
    {
        GameId = gameId;
        LogicWasmBytes = logicWasmBytes;
        LogicDigest = logicDigest;
        BootstrapPacks = bootstrapPacks;
        LiveOpsOverlays = liveOpsOverlays;
    }

    public StaticDataPackArtifact? FindOverlayById(string overlayId) =>
        LiveOpsOverlays.FirstOrDefault(o => string.Equals(o.Id, overlayId, StringComparison.Ordinal));

    public StaticDataPackArtifact? FindOverlayByDigest(Sha256Digest digest) =>
        LiveOpsOverlays.FirstOrDefault(o => o.Digest == digest);

    public ContentAddressedArtifactStore CreateTrustedArtifactStore()
    {
        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog: true);
        Sha256Digest registeredLogic = store.RegisterLogicComponent(LogicWasmBytes, markTrusted: true);
        if (registeredLogic != LogicDigest)
        {
            throw new InvalidOperationException(
                $"Registered logic digest {registeredLogic} does not match catalog digest {LogicDigest}.");
        }

        foreach (StaticDataPackArtifact pack in AllStaticDataPacks)
        {
            Sha256Digest registeredPack = store.RegisterStaticData(pack.Payload, markTrusted: true);
            if (registeredPack != pack.Digest)
            {
                throw new InvalidOperationException(
                    $"Registered static data pack '{pack.Id}' digest {registeredPack} does not match catalog digest {pack.Digest}.");
            }
        }

        return store;
    }

    public IReadOnlyList<BundledArtifact> BuildBundledArtifacts()
    {
        var list = new List<BundledArtifact>(1 + BootstrapPacks.Count + LiveOpsOverlays.Count)
        {
            new(BundledArtifactKind.WasmComponent, LogicDigest, LogicWasmBytes),
        };

        foreach (StaticDataPackArtifact pack in AllStaticDataPacks)
        {
            list.Add(new BundledArtifact(BundledArtifactKind.StaticDataValue, pack.Digest, pack.EncodedPayloadBytes));
        }

        return list;
    }

    public static TermFarmCatalog LoadDefault() =>
        LoadFromDirectory(ResolveDefaultArtifactsDirectory());

    public static string ResolveDefaultArtifactsDirectory()
    {
        string alongsideExe = Path.Combine(AppContext.BaseDirectory, "artifacts");
        if (File.Exists(Path.Combine(alongsideExe, "catalog.json")))
        {
            return alongsideExe;
        }

        string? dir = AppContext.BaseDirectory;
        while (dir is not null)
        {
            string candidate = Path.Combine(dir, "examples", "termfarm", "artifacts");
            if (File.Exists(Path.Combine(candidate, "catalog.json")))
            {
                return candidate;
            }
            dir = Directory.GetParent(dir)?.FullName;
        }

        throw new FileNotFoundException(
            "Could not locate TermFarm artifacts/catalog.json. Run examples/termfarm/gamelogic/build.ps1 first.");
    }

    public static TermFarmCatalog LoadFromDirectory(string artifactsDirectory)
    {
        string catalogPath = Path.Combine(artifactsDirectory, "catalog.json");
        if (!File.Exists(catalogPath))
        {
            throw new FileNotFoundException($"Missing TermFarm catalog manifest at '{catalogPath}'.", catalogPath);
        }

        using JsonDocument doc = JsonDocument.Parse(File.ReadAllBytes(catalogPath));
        JsonElement root = doc.RootElement;

        string gameId = root.GetProperty("gameId").GetString()
            ?? throw new InvalidDataException("catalog.json missing 'gameId'.");

        JsonElement logicEl = root.GetProperty("logic");
        string logicRelPath = logicEl.GetProperty("file").GetString()
            ?? throw new InvalidDataException("catalog.json missing 'logic.file'.");
        Sha256Digest expectedLogicDigest = Sha256Digest.ParseHex(
            logicEl.GetProperty("sha256").GetString()
            ?? throw new InvalidDataException("catalog.json missing 'logic.sha256'."));

        string logicFullPath = Path.Combine(artifactsDirectory, logicRelPath.Replace('/', Path.DirectorySeparatorChar));
        byte[] wasmBytes = File.ReadAllBytes(logicFullPath);
        Sha256Digest actualLogicDigest = CanonicalHasher.HashWasmBytes(wasmBytes);
        if (actualLogicDigest != expectedLogicDigest)
        {
            throw new InvalidDataException(
                $"WASM logic digest mismatch for '{logicRelPath}': catalog expected {expectedLogicDigest}, computed {actualLogicDigest}.");
        }

        List<StaticDataPackArtifact> bootstrap = LoadPackArray(artifactsDirectory, root.GetProperty("bootstrapPacks"));
        List<StaticDataPackArtifact> overlays = LoadPackArray(artifactsDirectory, root.GetProperty("liveOpsOverlays"));

        return new TermFarmCatalog(gameId, wasmBytes, actualLogicDigest, bootstrap, overlays);
    }

    private static List<StaticDataPackArtifact> LoadPackArray(string artifactsDirectory, JsonElement arrayEl)
    {
        var packs = new List<StaticDataPackArtifact>();
        foreach (JsonElement item in arrayEl.EnumerateArray())
        {
            string id = item.GetProperty("id").GetString()!;
            string title = item.GetProperty("title").GetString()!;
            string icon = item.GetProperty("icon").GetString()!;
            string appliedMessage = item.GetProperty("appliedMessage").GetString()!;
            string ns = item.GetProperty("namespace").GetString()!;
            SemVer version = ParseSemVer(item.GetProperty("schemaVersion").GetString()!);
            DataLoadMode mode = ParseLoadMode(item.GetProperty("mode").GetString()!);
            string relFile = item.GetProperty("file").GetString()!;
            Sha256Digest expectedDigest = Sha256Digest.ParseHex(item.GetProperty("sha256").GetString()!);

            string fullPath = Path.Combine(artifactsDirectory, relFile.Replace('/', Path.DirectorySeparatorChar));
            byte[] encodedBytes = File.ReadAllBytes(fullPath);
            StructuredValue payload = WireCodec.DecodeStructuredValuePayload(encodedBytes);
            Sha256Digest actualDigest = CanonicalHasher.HashStructuredValue(payload);
            if (actualDigest != expectedDigest)
            {
                throw new InvalidDataException(
                    $"Static data pack '{id}' digest mismatch for '{relFile}': catalog expected {expectedDigest}, computed {actualDigest}.");
            }

            packs.Add(new StaticDataPackArtifact(
                id,
                title,
                icon,
                appliedMessage,
                ns,
                version,
                mode,
                relFile,
                actualDigest,
                encodedBytes,
                payload));
        }

        return packs;
    }

    private static SemVer ParseSemVer(string text)
    {
        string[] parts = text.Split('.');
        if (parts.Length != 3 ||
            !uint.TryParse(parts[0], out uint major) ||
            !uint.TryParse(parts[1], out uint minor) ||
            !uint.TryParse(parts[2], out uint patch))
        {
            throw new InvalidDataException($"Invalid semantic version '{text}' in catalog.json.");
        }
        return new SemVer(major, minor, patch);
    }

    private static DataLoadMode ParseLoadMode(string text) => text switch
    {
        "replace-all" => DataLoadMode.ReplaceAll,
        "overlay" => DataLoadMode.Overlay,
        _ => throw new InvalidDataException($"Unknown DataLoadMode '{text}' in catalog.json."),
    };
}
