using System.Text.Json;
using WasmGameQueue.Protocol;

namespace WasmGameQueue.Runtime.Artifacts;

/// <summary>
/// A verified WebAssembly logic component artifact loaded from an <see cref="ArtifactCatalog"/>.
/// </summary>
public sealed record CatalogLogicArtifact(
    string RelativeFile,
    Sha256Digest Digest,
    ReadOnlyMemory<byte> WasmBytes);

/// <summary>
/// A verified canonical <see cref="StructuredValue"/> static data pack loaded from an <see cref="ArtifactCatalog"/>.
/// </summary>
public sealed record CatalogStaticDataPack(
    string Id,
    string Namespace,
    SemVer SchemaVersion,
    DataLoadMode Mode,
    string RelativeFile,
    Sha256Digest Digest,
    ReadOnlyMemory<byte> EncodedPayloadBytes,
    StructuredValue Payload,
    IReadOnlyDictionary<string, string> Metadata)
{
    /// <summary>
    /// Returns an optional host-defined metadata string (for example <c>"title"</c> or <c>"icon"</c>),
    /// or <paramref name="fallback"/> when absent.
    /// </summary>
    public string GetMetadata(string key, string fallback = "") =>
        Metadata.TryGetValue(key, out string? value) ? value : fallback;

    /// <summary>
    /// Builds a <see cref="LoadStaticDataCommand"/> targeting this pack's namespace, schema version, digest, and mode.
    /// </summary>
    public LoadStaticDataCommand ToLoadCommand() =>
        new(Namespace, SchemaVersion, Digest, Mode);

    /// <summary>
    /// Builds the WIT <see cref="StaticDataPack"/> record representing this artifact.
    /// </summary>
    public StaticDataPack ToStaticDataPack() =>
        new(Namespace, SchemaVersion, Digest, Mode, Payload);
}

/// <summary>
/// Game-agnostic host catalog loader that reads a JSON manifest (<c>catalog.json</c>) together with its
/// referenced <c>.wasm</c> component and canonical <c>.wgqv</c> static data packs, verifying every
/// <c>SHA-256</c> digest and canonical <see cref="StructuredValue"/> invariant before exposing artifacts.
/// </summary>
public sealed class ArtifactCatalog
{
    public const string DefaultManifestFileName = "catalog.json";

    private static readonly HashSet<string> ReservedPackProperties = new(StringComparer.Ordinal)
    {
        "id",
        "namespace",
        "schemaVersion",
        "mode",
        "file",
        "sha256",
        "metadata",
    };

    private readonly Dictionary<string, CatalogStaticDataPack> _packsById;
    private readonly Dictionary<Sha256Digest, CatalogStaticDataPack> _packsByDigest;
    private readonly SortedDictionary<string, List<CatalogStaticDataPack>> _packsByNamespace;
    private readonly List<CatalogStaticDataPack> _allPacks;

    public string GameId { get; }
    public CatalogLogicArtifact Logic { get; }
    public IReadOnlyList<CatalogStaticDataPack> BootstrapPacks { get; }
    public IReadOnlyList<CatalogStaticDataPack> LiveOpsOverlays { get; }
    public IReadOnlyList<CatalogStaticDataPack> AllStaticDataPacks => _allPacks;

    private ArtifactCatalog(
        string gameId,
        CatalogLogicArtifact logic,
        List<CatalogStaticDataPack> bootstrapPacks,
        List<CatalogStaticDataPack> liveOpsOverlays)
    {
        GameId = gameId;
        Logic = logic;
        BootstrapPacks = bootstrapPacks;
        LiveOpsOverlays = liveOpsOverlays;

        _allPacks = new List<CatalogStaticDataPack>(bootstrapPacks.Count + liveOpsOverlays.Count);
        _allPacks.AddRange(bootstrapPacks);
        _allPacks.AddRange(liveOpsOverlays);

        _packsById = new Dictionary<string, CatalogStaticDataPack>(_allPacks.Count, StringComparer.Ordinal);
        _packsByDigest = new Dictionary<Sha256Digest, CatalogStaticDataPack>(_allPacks.Count);
        _packsByNamespace = new SortedDictionary<string, List<CatalogStaticDataPack>>(
            Comparer<string>.Create(StructuredValue.CompareUtf8Keys));

        foreach (CatalogStaticDataPack pack in _allPacks)
        {
            if (!_packsById.TryAdd(pack.Id, pack))
            {
                throw new InvalidDataException($"Duplicate static data pack id '{pack.Id}' in catalog manifest.");
            }

            _packsByDigest[pack.Digest] = pack;

            if (!_packsByNamespace.TryGetValue(pack.Namespace, out List<CatalogStaticDataPack>? list))
            {
                list = [];
                _packsByNamespace[pack.Namespace] = list;
            }
            list.Add(pack);
        }
    }

    /// <summary>
    /// Loads and verifies a catalog from a local directory containing <paramref name="manifestFileName"/>
    /// and its relative artifact files. Prevents path traversal outside <paramref name="artifactsDirectory"/>.
    /// </summary>
    public static ArtifactCatalog LoadFromDirectory(
        string artifactsDirectory,
        string manifestFileName = DefaultManifestFileName,
        uint maxArenaNodes = 65_536)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(artifactsDirectory);
        ArgumentException.ThrowIfNullOrWhiteSpace(manifestFileName);

        string rootFullPath = Path.GetFullPath(artifactsDirectory);
        if (!Directory.Exists(rootFullPath))
        {
            throw new DirectoryNotFoundException($"Artifact catalog directory '{rootFullPath}' does not exist.");
        }

        return Load(
            relativePath => ReadSafeRelativeFile(rootFullPath, relativePath),
            manifestFileName,
            maxArenaNodes);
    }

    /// <summary>
    /// Loads and verifies a catalog synchronously using a custom relative-path byte resolver
    /// (for example embedded resources, zip entries, or in-memory test fixtures).
    /// </summary>
    public static ArtifactCatalog Load(
        Func<string, byte[]> fetchBytes,
        string manifestFileName = DefaultManifestFileName,
        uint maxArenaNodes = 65_536)
    {
        ArgumentNullException.ThrowIfNull(fetchBytes);
        ArgumentException.ThrowIfNullOrWhiteSpace(manifestFileName);

        byte[] manifestBytes = fetchBytes(manifestFileName);
        ParsedManifest manifest = ParseManifest(manifestBytes);

        byte[] wasmBytes = fetchBytes(manifest.LogicFile);
        CatalogLogicArtifact logic = VerifyLogic(manifest.LogicFile, manifest.LogicDigest, wasmBytes);

        var bootstrap = new List<CatalogStaticDataPack>(manifest.BootstrapPacks.Count);
        foreach (ManifestPackEntry entry in manifest.BootstrapPacks)
        {
            bootstrap.Add(VerifyPack(entry, fetchBytes(entry.RelativeFile), maxArenaNodes));
        }

        var overlays = new List<CatalogStaticDataPack>(manifest.LiveOpsOverlays.Count);
        foreach (ManifestPackEntry entry in manifest.LiveOpsOverlays)
        {
            overlays.Add(VerifyPack(entry, fetchBytes(entry.RelativeFile), maxArenaNodes));
        }

        return new ArtifactCatalog(manifest.GameId, logic, bootstrap, overlays);
    }

    /// <summary>Suffix of the detached signature next to a manifest (<c>catalog.json.sig</c>).</summary>
    public const string SignatureSuffix = ".sig";

    /// <summary>
    /// Signs the exact bytes of a catalog manifest; write the result to the manifest path plus
    /// <see cref="SignatureSuffix"/>.
    /// </summary>
    public static byte[] SignManifest(HmacKeyRing keys, ReadOnlySpan<byte> manifestBytes, ulong issuedAtUnixMs)
    {
        ArgumentNullException.ThrowIfNull(keys);
        ParsedManifest manifest = ParseManifest(manifestBytes.ToArray());
        return keys.SignCatalog(CatalogSignature.ForManifest(manifest.GameId, manifestBytes, issuedAtUnixMs));
    }

    /// <summary>
    /// Like <see cref="Load"/>, but first checks the manifest against its HMAC signature
    /// (<c>&lt;manifest&gt;.sig</c>), so only catalogs published by a holder of the key are trusted.
    /// Throws <see cref="SignatureException"/> for a bad signature and <see cref="InvalidDataException"/>
    /// when the manifest does not match it.
    /// </summary>
    public static ArtifactCatalog LoadSigned(
        Func<string, byte[]> fetchBytes,
        HmacKeyRing keys,
        string manifestFileName = DefaultManifestFileName,
        uint maxArenaNodes = 65_536)
    {
        ArgumentNullException.ThrowIfNull(fetchBytes);
        ArgumentNullException.ThrowIfNull(keys);
        byte[] manifestBytes = fetchBytes(manifestFileName);
        CatalogSignature signature = keys.VerifyCatalog(fetchBytes(manifestFileName + SignatureSuffix));
        if (signature.ManifestDigest != Sha256Digest.Compute(manifestBytes))
        {
            throw new InvalidDataException($"Catalog manifest '{manifestFileName}' does not match its signature.");
        }

        ArtifactCatalog catalog = Load(
            path => path == manifestFileName ? manifestBytes : fetchBytes(path),
            manifestFileName,
            maxArenaNodes);
        if (catalog.GameId != signature.GameId)
        {
            throw new InvalidDataException(
                $"Catalog game id '{catalog.GameId}' does not match its signature ('{signature.GameId}').");
        }
        return catalog;
    }

    public static ArtifactCatalog LoadSignedFromDirectory(
        string artifactsDirectory,
        HmacKeyRing keys,
        string manifestFileName = DefaultManifestFileName,
        uint maxArenaNodes = 65_536)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(artifactsDirectory);
        string rootFullPath = Path.GetFullPath(artifactsDirectory);
        return LoadSigned(relativePath => ReadSafeRelativeFile(rootFullPath, relativePath), keys, manifestFileName, maxArenaNodes);
    }

    /// <summary>
    /// Loads and verifies a catalog asynchronously using a custom relative-path byte fetcher
    /// (for example HTTP/CDN downloads, cloud object storage, or async file I/O).
    /// </summary>
    public static async Task<ArtifactCatalog> LoadAsync(
        Func<string, CancellationToken, Task<byte[]>> fetchBytesAsync,
        string manifestFileName = DefaultManifestFileName,
        uint maxArenaNodes = 65_536,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(fetchBytesAsync);
        ArgumentException.ThrowIfNullOrWhiteSpace(manifestFileName);

        byte[] manifestBytes = await fetchBytesAsync(manifestFileName, cancellationToken).ConfigureAwait(false);
        ParsedManifest manifest = ParseManifest(manifestBytes);

        byte[] wasmBytes = await fetchBytesAsync(manifest.LogicFile, cancellationToken).ConfigureAwait(false);
        CatalogLogicArtifact logic = VerifyLogic(manifest.LogicFile, manifest.LogicDigest, wasmBytes);

        var bootstrap = new List<CatalogStaticDataPack>(manifest.BootstrapPacks.Count);
        foreach (ManifestPackEntry entry in manifest.BootstrapPacks)
        {
            byte[] payloadBytes = await fetchBytesAsync(entry.RelativeFile, cancellationToken).ConfigureAwait(false);
            bootstrap.Add(VerifyPack(entry, payloadBytes, maxArenaNodes));
        }

        var overlays = new List<CatalogStaticDataPack>(manifest.LiveOpsOverlays.Count);
        foreach (ManifestPackEntry entry in manifest.LiveOpsOverlays)
        {
            byte[] payloadBytes = await fetchBytesAsync(entry.RelativeFile, cancellationToken).ConfigureAwait(false);
            overlays.Add(VerifyPack(entry, payloadBytes, maxArenaNodes));
        }

        return new ArtifactCatalog(manifest.GameId, logic, bootstrap, overlays);
    }

    /// <summary>
    /// Returns all static data namespaces declared in this catalog in canonical UTF-8 sorted order.
    /// </summary>
    public IReadOnlyList<string> GetNamespaces() => _packsByNamespace.Keys.ToArray();

    /// <summary>
    /// Returns <see langword="true"/> if this catalog contains at least one pack for <paramref name="namespace"/>.
    /// </summary>
    public bool HasNamespace(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        return _packsByNamespace.ContainsKey(@namespace);
    }

    /// <summary>
    /// Returns all static data packs (bootstrap packs followed by live-ops overlays) targeting <paramref name="namespace"/>.
    /// </summary>
    public IReadOnlyList<CatalogStaticDataPack> GetStaticDataPacks(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        return _packsByNamespace.TryGetValue(@namespace, out List<CatalogStaticDataPack>? packs)
            ? packs.AsReadOnly()
            : [];
    }

    /// <summary>
    /// Returns only the bootstrap static data packs targeting <paramref name="namespace"/>.
    /// </summary>
    public IReadOnlyList<CatalogStaticDataPack> GetBootstrapPacks(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        return BootstrapPacks
            .Where(p => string.Equals(p.Namespace, @namespace, StringComparison.Ordinal))
            .ToArray();
    }

    /// <summary>
    /// Returns only the live-ops overlay static data packs targeting <paramref name="namespace"/>.
    /// </summary>
    public IReadOnlyList<CatalogStaticDataPack> GetLiveOpsOverlays(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        return LiveOpsOverlays
            .Where(p => string.Equals(p.Namespace, @namespace, StringComparison.Ordinal))
            .ToArray();
    }

    public CatalogStaticDataPack? FindPackById(string packId)
    {
        ArgumentNullException.ThrowIfNull(packId);
        return _packsById.GetValueOrDefault(packId);
    }

    public CatalogStaticDataPack? FindOverlayById(string overlayId)
    {
        ArgumentNullException.ThrowIfNull(overlayId);
        return LiveOpsOverlays.FirstOrDefault(o => string.Equals(o.Id, overlayId, StringComparison.Ordinal));
    }

    public CatalogStaticDataPack? FindPackByDigest(Sha256Digest digest) =>
        _packsByDigest.GetValueOrDefault(digest);

    public CatalogStaticDataPack? FindOverlayByDigest(Sha256Digest digest) =>
        LiveOpsOverlays.FirstOrDefault(o => o.Digest == digest);

    /// <summary>
    /// Creates a new <see cref="ContentAddressedArtifactStore"/> populated with this catalog's
    /// verified logic component and all static data packs.
    /// </summary>
    public ContentAddressedArtifactStore CreateArtifactStore(
        bool enforceTrustedCatalog = true,
        bool markTrusted = true)
    {
        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog);
        RegisterInto(store, markTrusted);
        return store;
    }

    /// <summary>
    /// Registers this catalog's logic component and all static data packs into an existing store.
    /// </summary>
    public void RegisterInto(ContentAddressedArtifactStore store, bool markTrusted = true)
    {
        ArgumentNullException.ThrowIfNull(store);

        Sha256Digest registeredLogic = store.RegisterLogicComponent(Logic.WasmBytes, markTrusted);
        if (registeredLogic != Logic.Digest)
        {
            throw new InvalidOperationException(
                $"Registered logic digest {registeredLogic} does not match catalog digest {Logic.Digest}.");
        }

        foreach (CatalogStaticDataPack pack in _allPacks)
        {
            Sha256Digest registeredPack = store.RegisterStaticData(pack.Payload, markTrusted);
            if (registeredPack != pack.Digest)
            {
                throw new InvalidOperationException(
                    $"Registered static data pack '{pack.Id}' digest {registeredPack} does not match catalog digest {pack.Digest}.");
            }
        }
    }

    /// <summary>
    /// Builds the ordered <see cref="LoadStaticDataCommand"/> payloads for bootstrapping a new session.
    /// </summary>
    public IReadOnlyList<LoadStaticDataCommand> CreateBootstrapStaticDataCommands() =>
        BootstrapPacks.Select(p => p.ToLoadCommand()).ToArray();

    /// <summary>
    /// Builds the <see cref="BundledArtifact"/> entries for embedding this catalog inside a portable <c>WGQI</c> archive.
    /// </summary>
    public IReadOnlyList<BundledArtifact> BuildBundledArtifacts()
    {
        var artifacts = new List<BundledArtifact>(1 + _allPacks.Count)
        {
            new(BundledArtifactKind.WasmComponent, Logic.Digest, Logic.WasmBytes),
        };

        foreach (CatalogStaticDataPack pack in _allPacks)
        {
            artifacts.Add(new BundledArtifact(
                BundledArtifactKind.StaticDataValue,
                pack.Digest,
                pack.EncodedPayloadBytes));
        }

        return artifacts;
    }

    private sealed record ManifestPackEntry(
        string Id,
        string Namespace,
        SemVer SchemaVersion,
        DataLoadMode Mode,
        string RelativeFile,
        Sha256Digest Digest,
        Dictionary<string, string> Metadata);

    private sealed record ParsedManifest(
        string GameId,
        string LogicFile,
        Sha256Digest LogicDigest,
        List<ManifestPackEntry> BootstrapPacks,
        List<ManifestPackEntry> LiveOpsOverlays);

    private static ParsedManifest ParseManifest(byte[] manifestBytes)
    {
        using JsonDocument doc = JsonDocument.Parse(manifestBytes);
        JsonElement root = doc.RootElement;
        if (root.ValueKind != JsonValueKind.Object)
        {
            throw new InvalidDataException("Catalog manifest root must be a JSON object.");
        }

        string gameId = RequireString(root, "gameId", "catalog manifest");

        if (!root.TryGetProperty("logic", out JsonElement logicEl) || logicEl.ValueKind != JsonValueKind.Object)
        {
            throw new InvalidDataException("Catalog manifest missing 'logic' object.");
        }

        string logicFile = RequireString(logicEl, "file", "logic");
        Sha256Digest logicDigest = ParseDigest(RequireString(logicEl, "sha256", "logic"), "logic.sha256");

        List<ManifestPackEntry> bootstrap = root.TryGetProperty("bootstrapPacks", out JsonElement bootEl)
            ? ParsePackArray(bootEl, "bootstrapPacks")
            : [];

        List<ManifestPackEntry> overlays = root.TryGetProperty("liveOpsOverlays", out JsonElement overlayEl)
            ? ParsePackArray(overlayEl, "liveOpsOverlays")
            : [];

        return new ParsedManifest(gameId, logicFile, logicDigest, bootstrap, overlays);
    }

    private static List<ManifestPackEntry> ParsePackArray(JsonElement arrayEl, string sectionName)
    {
        if (arrayEl.ValueKind != JsonValueKind.Array)
        {
            throw new InvalidDataException($"Catalog section '{sectionName}' must be a JSON array.");
        }

        var entries = new List<ManifestPackEntry>();
        foreach (JsonElement item in arrayEl.EnumerateArray())
        {
            if (item.ValueKind != JsonValueKind.Object)
            {
                throw new InvalidDataException($"Catalog section '{sectionName}' entries must be JSON objects.");
            }

            string id = RequireString(item, "id", sectionName);
            string ns = RequireString(item, "namespace", id);
            SemVer version = ParseSemVer(RequireString(item, "schemaVersion", id));
            DataLoadMode mode = ParseLoadMode(RequireString(item, "mode", id));
            string relFile = RequireString(item, "file", id);
            Sha256Digest digest = ParseDigest(RequireString(item, "sha256", id), $"{id}.sha256");

            var metadata = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (JsonProperty prop in item.EnumerateObject())
            {
                if (prop.Name == "metadata" && prop.Value.ValueKind == JsonValueKind.Object)
                {
                    foreach (JsonProperty metaProp in prop.Value.EnumerateObject())
                    {
                        if (metaProp.Value.ValueKind == JsonValueKind.String)
                        {
                            metadata[metaProp.Name] = metaProp.Value.GetString()!;
                        }
                    }
                }
                else if (!ReservedPackProperties.Contains(prop.Name) && prop.Value.ValueKind == JsonValueKind.String)
                {
                    metadata[prop.Name] = prop.Value.GetString()!;
                }
            }

            entries.Add(new ManifestPackEntry(id, ns, version, mode, relFile, digest, metadata));
        }

        return entries;
    }

    private static CatalogLogicArtifact VerifyLogic(string relFile, Sha256Digest expectedDigest, byte[] wasmBytes)
    {
        Sha256Digest actualDigest = CanonicalHasher.HashWasmBytes(wasmBytes);
        if (actualDigest != expectedDigest)
        {
            throw new InvalidDataException(
                $"WASM logic digest mismatch for '{relFile}': catalog expected {expectedDigest}, computed {actualDigest}.");
        }

        return new CatalogLogicArtifact(relFile, actualDigest, wasmBytes);
    }

    private static CatalogStaticDataPack VerifyPack(
        ManifestPackEntry entry,
        byte[] encodedBytes,
        uint maxArenaNodes)
    {
        StructuredValue payload = WireCodec.DecodeStructuredValuePayload(encodedBytes, maxArenaNodes);
        Sha256Digest actualDigest = CanonicalHasher.HashStructuredValue(payload);
        if (actualDigest != entry.Digest)
        {
            throw new InvalidDataException(
                $"Static data pack '{entry.Id}' digest mismatch for '{entry.RelativeFile}': catalog expected {entry.Digest}, computed {actualDigest}.");
        }

        return new CatalogStaticDataPack(
            entry.Id,
            entry.Namespace,
            entry.SchemaVersion,
            entry.Mode,
            entry.RelativeFile,
            actualDigest,
            encodedBytes,
            payload,
            entry.Metadata.AsReadOnly());
    }

    private static byte[] ReadSafeRelativeFile(string rootFullPath, string relativePath)
    {
        if (string.IsNullOrWhiteSpace(relativePath) || Path.IsPathRooted(relativePath))
        {
            throw new InvalidDataException($"Catalog artifact path '{relativePath}' must be a relative path.");
        }

        string normalizedRoot = rootFullPath.EndsWith(Path.DirectorySeparatorChar)
            ? rootFullPath
            : rootFullPath + Path.DirectorySeparatorChar;
        string candidateFullPath = Path.GetFullPath(
            Path.Combine(rootFullPath, relativePath.Replace('/', Path.DirectorySeparatorChar)));

        StringComparison pathComparison = OperatingSystem.IsWindows()
            ? StringComparison.OrdinalIgnoreCase
            : StringComparison.Ordinal;

        if (!candidateFullPath.StartsWith(normalizedRoot, pathComparison))
        {
            throw new InvalidDataException(
                $"Catalog artifact path '{relativePath}' escapes root directory '{rootFullPath}'.");
        }

        if (!File.Exists(candidateFullPath))
        {
            throw new FileNotFoundException(
                $"Catalog artifact file '{relativePath}' was not found at '{candidateFullPath}'.",
                candidateFullPath);
        }

        return File.ReadAllBytes(candidateFullPath);
    }

    private static string RequireString(JsonElement obj, string propertyName, string context)
    {
        if (!obj.TryGetProperty(propertyName, out JsonElement val) ||
            val.ValueKind != JsonValueKind.String ||
            string.IsNullOrEmpty(val.GetString()))
        {
            throw new InvalidDataException($"Missing required string property '{propertyName}' in {context}.");
        }

        return val.GetString()!;
    }

    private static Sha256Digest ParseDigest(string hex, string context)
    {
        try
        {
            return Sha256Digest.ParseHex(hex);
        }
        catch (FormatException ex)
        {
            throw new InvalidDataException($"Invalid SHA-256 digest in '{context}': {ex.Message}", ex);
        }
    }

    private static SemVer ParseSemVer(string text)
    {
        string[] parts = text.Split('.');
        if (parts.Length != 3 ||
            !uint.TryParse(parts[0], out uint major) ||
            !uint.TryParse(parts[1], out uint minor) ||
            !uint.TryParse(parts[2], out uint patch))
        {
            throw new InvalidDataException($"Invalid semantic version '{text}' in catalog manifest.");
        }

        return new SemVer(major, minor, patch);
    }

    private static DataLoadMode ParseLoadMode(string text) => text switch
    {
        "replace-all" => DataLoadMode.ReplaceAll,
        "overlay" => DataLoadMode.Overlay,
        _ => throw new InvalidDataException($"Unknown DataLoadMode '{text}' in catalog manifest."),
    };
}
