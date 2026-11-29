using System.Text.Encodings.Web;
using System.Text.Json;
using TermFarm2.Data;
using WasmGameQueue.Protocol;

if (args.Length != 2)
{
    Console.Error.WriteLine("Usage: TermFarm2.Packager <input-zero-import-component.wasm> <output-artifacts-dir>");
    return 1;
}

string inputWasmPath = Path.GetFullPath(args[0]);
string artifactsDir = Path.GetFullPath(args[1]);
const string outputWasmFile = "termfarm2_logic.wasm";
string outputWasmPath = Path.Combine(artifactsDir, outputWasmFile);

Directory.CreateDirectory(artifactsDir);

byte[] componentBytes = File.ReadAllBytes(inputWasmPath);
File.WriteAllBytes(outputWasmPath, componentBytes);
Sha256Digest logicDigest = CanonicalHasher.HashWasmBytes(componentBytes);

Console.WriteLine(
    $"Packaged zero-import C# WebAssembly Component: {outputWasmPath} ({componentBytes.Length:N0} bytes, sha256={logicDigest.ToHex()[..12]}…)");

IReadOnlyList<BuiltDataPack> bootstrapPacks = TermFarm2StaticData.BuildBootstrapPacks();
IReadOnlyList<BuiltDataPack> liveOpsOverlays = TermFarm2StaticData.BuildLiveOpsOverlays();

foreach (BuiltDataPack pack in bootstrapPacks.Concat(liveOpsOverlays))
{
    string packPath = Path.Combine(artifactsDir, pack.RelativeFile.Replace('/', Path.DirectorySeparatorChar));
    Directory.CreateDirectory(Path.GetDirectoryName(packPath)!);
    File.WriteAllBytes(packPath, pack.EncodedPayloadBytes);
    Console.WriteLine(
        $"Wrote canonical static data pack: {packPath} ({pack.EncodedPayloadBytes.Length} bytes, sha256={pack.Digest.ToHex()[..12]}…)");
}

var manifest = new
{
    gameId = TermFarm2StaticData.GameId,
    logic = new
    {
        file = outputWasmFile,
        sha256 = logicDigest.ToHex(),
    },
    bootstrapPacks = bootstrapPacks.Select(ToJsonPack).ToArray(),
    liveOpsOverlays = liveOpsOverlays.Select(ToJsonPack).ToArray(),
};

var jsonOptions = new JsonSerializerOptions
{
    WriteIndented = true,
    Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
};

string catalogPath = Path.Combine(artifactsDir, "catalog.json");
File.WriteAllText(catalogPath, JsonSerializer.Serialize(manifest, jsonOptions) + "\n");
Console.WriteLine($"Wrote catalog manifest: {catalogPath}");
return 0;

static object ToJsonPack(BuiltDataPack pack) => new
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
