using System.Text.Encodings.Web;
using System.Text.Json;
using WasmGameQueue.Protocol;

namespace WasmGameQueue.Packager;

/// <summary>
/// Writes a game's logic component, canonical static data packs, and <c>catalog.json</c>
/// into an artifacts directory. A game's packager program only supplies its <see cref="GameCatalog"/>.
/// </summary>
public static class ArtifactPackager
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    };

    /// <summary>CLI entry point: <c>&lt;input-zero-import-component.wasm&gt; &lt;output-artifacts-dir&gt;</c>.</summary>
    public static int Run(string[] args, GameCatalog catalog)
    {
        if (args.Length != 2)
        {
            Console.Error.WriteLine("Usage: <packager> <input-zero-import-component.wasm> <output-artifacts-dir>");
            return 1;
        }

        Package(catalog, args[0], args[1]);
        return 0;
    }

    public static void Package(GameCatalog catalog, string inputWasmPath, string artifactsDir)
    {
        inputWasmPath = Path.GetFullPath(inputWasmPath);
        artifactsDir = Path.GetFullPath(artifactsDir);
        string outputWasmPath = Path.Combine(artifactsDir, catalog.LogicFile);

        Directory.CreateDirectory(artifactsDir);

        byte[] componentBytes = File.ReadAllBytes(inputWasmPath);
        File.WriteAllBytes(outputWasmPath, componentBytes);
        Sha256Digest logicDigest = CanonicalHasher.HashWasmBytes(componentBytes);

        Console.WriteLine(
            $"Packaged zero-import C# WebAssembly Component: {outputWasmPath} ({componentBytes.Length:N0} bytes, sha256={logicDigest.ToHex()[..12]}.)");

        foreach (DataPack pack in catalog.BootstrapPacks.Concat(catalog.LiveOpsOverlays))
        {
            string packPath = Path.Combine(artifactsDir, pack.RelativeFile.Replace('/', Path.DirectorySeparatorChar));
            Directory.CreateDirectory(Path.GetDirectoryName(packPath)!);
            File.WriteAllBytes(packPath, pack.EncodedPayloadBytes);
            Console.WriteLine(
                $"Wrote canonical static data pack: {packPath} ({pack.EncodedPayloadBytes.Length} bytes, sha256={pack.Digest.ToHex()[..12]}.)");
        }

        var manifest = new
        {
            gameId = catalog.GameId,
            logic = new
            {
                file = catalog.LogicFile,
                sha256 = logicDigest.ToHex(),
            },
            bootstrapPacks = catalog.BootstrapPacks.Select(ToJsonPack).ToArray(),
            liveOpsOverlays = catalog.LiveOpsOverlays.Select(ToJsonPack).ToArray(),
        };

        string catalogPath = Path.Combine(artifactsDir, "catalog.json");
        File.WriteAllText(catalogPath, JsonSerializer.Serialize(manifest, JsonOptions) + "\n");
        Console.WriteLine($"Wrote catalog manifest: {catalogPath}");
    }

    private static object ToJsonPack(DataPack pack) => new
    {
        id = pack.Id,
        title = pack.Title,
        icon = pack.Icon,
        appliedMessage = pack.AppliedMessage,
        @namespace = pack.Namespace,
        schemaVersion = pack.SchemaVersion.ToString(),
        mode = pack.Mode == DataLoadMode.ReplaceAll ? "replace-all" : "overlay",
        file = pack.RelativeFile,
        sha256 = pack.Digest.ToHex(),
    };
}
