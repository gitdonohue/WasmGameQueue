using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;

namespace TermFarm2.Client;

/// <summary>
/// Presentation-friendly view over a runtime <see cref="CatalogStaticDataPack"/> carrying
/// optional host UI metadata (<c>title</c>, <c>icon</c>, <c>appliedMessage</c>) authored in <c>gamelogic/data</c>.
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
    StructuredValue Payload)
{
    public static StaticDataPackArtifact FromCatalogPack(CatalogStaticDataPack pack) =>
        new(
            pack.Id,
            pack.GetMetadata("title", pack.Id),
            pack.GetMetadata("icon"),
            pack.GetMetadata("appliedMessage", $"Applied static data pack '{pack.Id}'."),
            pack.Namespace,
            pack.SchemaVersion,
            pack.Mode,
            pack.RelativeFile,
            pack.Digest,
            pack.EncodedPayloadBytes,
            pack.Payload);
}

/// <summary>
/// Thin TermFarm2 wrapper over the game-agnostic <see cref="ArtifactCatalog"/> loader in
/// <c>WasmGameQueue.Runtime.Artifacts</c>, resolving the default <c>examples/termfarm2/artifacts/</c> directory.
/// </summary>
public sealed class TermFarm2Catalog
{
    public ArtifactCatalog Inner { get; }
    public string GameId => Inner.GameId;
    public ReadOnlyMemory<byte> LogicWasmBytes => Inner.Logic.WasmBytes;
    public Sha256Digest LogicDigest => Inner.Logic.Digest;
    public IReadOnlyList<StaticDataPackArtifact> BootstrapPacks { get; }
    public IReadOnlyList<StaticDataPackArtifact> LiveOpsOverlays { get; }

    public IEnumerable<StaticDataPackArtifact> AllStaticDataPacks =>
        BootstrapPacks.Concat(LiveOpsOverlays);

    public TermFarm2Catalog(ArtifactCatalog inner)
    {
        Inner = inner ?? throw new ArgumentNullException(nameof(inner));
        BootstrapPacks = inner.BootstrapPacks.Select(StaticDataPackArtifact.FromCatalogPack).ToArray();
        LiveOpsOverlays = inner.LiveOpsOverlays.Select(StaticDataPackArtifact.FromCatalogPack).ToArray();
    }

    public IReadOnlyList<string> GetNamespaces() => Inner.GetNamespaces();

    public IReadOnlyList<CatalogStaticDataPack> GetStaticDataPacks(string @namespace) =>
        Inner.GetStaticDataPacks(@namespace);

    public StaticDataPackArtifact? FindOverlayById(string overlayId) =>
        LiveOpsOverlays.FirstOrDefault(o => string.Equals(o.Id, overlayId, StringComparison.Ordinal));

    public StaticDataPackArtifact? FindOverlayByDigest(Sha256Digest digest) =>
        LiveOpsOverlays.FirstOrDefault(o => o.Digest == digest);

    public ContentAddressedArtifactStore CreateTrustedArtifactStore() =>
        Inner.CreateArtifactStore(enforceTrustedCatalog: true, markTrusted: true);

    public IReadOnlyList<BundledArtifact> BuildBundledArtifacts() =>
        Inner.BuildBundledArtifacts();

    public static TermFarm2Catalog LoadDefault() =>
        LoadFromDirectory(ResolveDefaultArtifactsDirectory());

    public static TermFarm2Catalog LoadFromDirectory(string artifactsDirectory) =>
        new(ArtifactCatalog.LoadFromDirectory(artifactsDirectory));

    public static string ResolveDefaultArtifactsDirectory()
    {
        string alongsideExe = Path.Combine(AppContext.BaseDirectory, "artifacts");
        if (File.Exists(Path.Combine(alongsideExe, ArtifactCatalog.DefaultManifestFileName)))
        {
            return alongsideExe;
        }

        string? dir = AppContext.BaseDirectory;
        while (dir is not null)
        {
            string candidate = Path.Combine(dir, "examples", "termfarm2", "artifacts");
            if (File.Exists(Path.Combine(candidate, ArtifactCatalog.DefaultManifestFileName)))
            {
                return candidate;
            }
            dir = Directory.GetParent(dir)?.FullName;
        }

        throw new FileNotFoundException(
            "Could not locate TermFarm2 artifacts/catalog.json. Run examples/termfarm2/gamelogic/build.ps1 first.");
    }
}
