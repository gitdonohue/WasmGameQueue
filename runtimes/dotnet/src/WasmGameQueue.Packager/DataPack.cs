using WasmGameQueue.Protocol;

namespace WasmGameQueue.Packager;

/// <summary>A static data pack with its canonical encoded payload.</summary>
/// <param name="RelativeFile">Path inside the artifacts directory, using <c>/</c> separators.</param>
public sealed record DataPack(
    string Id,
    string Title,
    string Icon,
    string AppliedMessage,
    string Namespace,
    SemVer SchemaVersion,
    DataLoadMode Mode,
    string RelativeFile,
    byte[] EncodedPayloadBytes,
    Sha256Digest Digest)
{
    /// <summary>Encodes <paramref name="value"/> as a canonical <c>WGQV</c> payload with its <c>WGQ-VAL</c> digest.</summary>
    public static DataPack Encode(
        string id,
        string title,
        string icon,
        string appliedMessage,
        string @namespace,
        SemVer schemaVersion,
        DataLoadMode mode,
        string relativeFile,
        StructuredValue value) =>
        new(
            id,
            title,
            icon,
            appliedMessage,
            @namespace,
            schemaVersion,
            mode,
            relativeFile,
            WireCodec.EncodeStructuredValuePayload(value),
            CanonicalHasher.HashStructuredValue(value));
}

/// <summary>Everything a game contributes to its artifacts directory.</summary>
/// <param name="LogicFile">File name of the logic component inside the artifacts directory.</param>
public sealed record GameCatalog(
    string GameId,
    string LogicFile,
    IReadOnlyList<DataPack> BootstrapPacks,
    IReadOnlyList<DataPack> LiveOpsOverlays);
