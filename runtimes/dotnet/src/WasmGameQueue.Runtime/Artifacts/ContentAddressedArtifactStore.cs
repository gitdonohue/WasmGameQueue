using WasmGameQueue.Protocol;

namespace WasmGameQueue.Runtime.Artifacts;

/// <summary>
/// In-memory content-addressed store (<c>SHA-256</c>) supporting both server-enforced
/// GaaS catalog allowlists and self-contained replay archive bundles.
/// </summary>
public sealed class ContentAddressedArtifactStore : IArtifactStore
{
    private readonly Dictionary<Sha256Digest, ReadOnlyMemory<byte>> _components = [];
    private readonly Dictionary<Sha256Digest, StructuredValue> _staticData = [];
    private readonly Dictionary<Sha256Digest, SnapshotEnvelope> _snapshots = [];
    private readonly HashSet<Sha256Digest> _trustedCatalog = [];

    /// <summary>
    /// When <see langword="true"/>, only logic and static-data digests explicitly registered
    /// as trusted in the server catalog may be loaded during queue execution.
    /// </summary>
    public bool EnforceTrustedCatalog { get; }

    public ContentAddressedArtifactStore(bool enforceTrustedCatalog = false)
    {
        EnforceTrustedCatalog = enforceTrustedCatalog;
    }

    public Sha256Digest RegisterLogicComponent(ReadOnlyMemory<byte> wasmBytes, bool markTrusted = true)
    {
        Sha256Digest digest = CanonicalHasher.HashWasmBytes(wasmBytes.Span);
        _components[digest] = wasmBytes.ToArray();
        if (markTrusted)
        {
            _trustedCatalog.Add(digest);
        }
        return digest;
    }

    public Sha256Digest RegisterStaticData(StructuredValue payload, bool markTrusted = true)
    {
        ArgumentNullException.ThrowIfNull(payload);
        payload.ValidateCanonical();
        Sha256Digest digest = CanonicalHasher.HashStructuredValue(payload);
        _staticData[digest] = payload;
        if (markTrusted)
        {
            _trustedCatalog.Add(digest);
        }
        return digest;
    }

    public void AllowlistDigest(Sha256Digest digest) => _trustedCatalog.Add(digest);

    public void StoreSnapshot(SnapshotEnvelope snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        Sha256Digest computed = CanonicalHasher.ComputeSnapshotDigest(
            snapshot.SessionId,
            snapshot.Sequence,
            snapshot.LogicalTick,
            snapshot.NextEventTick,
            snapshot.ExecutionProfile,
            snapshot.RollingTranscriptDigest,
            snapshot.LogicDigest,
            snapshot.LogicVersion,
            snapshot.StaticDataManifest,
            snapshot.GuestSnapshot);

        if (computed != snapshot.SnapshotDigest)
        {
            throw new ArgumentException(
                $"Snapshot digest mismatch: expected {computed}, got {snapshot.SnapshotDigest}.",
                nameof(snapshot));
        }

        _snapshots[snapshot.SnapshotDigest] = snapshot;
    }

    /// <summary>
    /// Imports inline artifacts from a decoded <c>WGQI</c> bundle, verifying SHA-256 digests.
    /// Untrusted client bundles should leave <paramref name="markTrusted"/> as <see langword="false"/>
    /// when <see cref="EnforceTrustedCatalog"/> is enabled on validation servers.
    /// </summary>
    public void ImportBundledArtifacts(IEnumerable<BundledArtifact> artifacts, bool markTrusted = false)
    {
        ArgumentNullException.ThrowIfNull(artifacts);
        foreach (BundledArtifact artifact in artifacts)
        {
            switch (artifact.Kind)
            {
                case BundledArtifactKind.WasmComponent:
                {
                    Sha256Digest actual = CanonicalHasher.HashWasmBytes(artifact.PayloadBytes.Span);
                    if (actual != artifact.Digest)
                    {
                        throw new WireFormatException(
                            $"Bundled WASM component digest mismatch: expected {artifact.Digest}, computed {actual}.");
                    }
                    _components[actual] = artifact.PayloadBytes.ToArray();
                    if (markTrusted) _trustedCatalog.Add(actual);
                    break;
                }

                case BundledArtifactKind.StaticDataValue:
                {
                    StructuredValue val = WireCodec.DecodeStructuredValuePayload(artifact.PayloadBytes.Span);
                    Sha256Digest actual = CanonicalHasher.HashStructuredValue(val);
                    if (actual != artifact.Digest)
                    {
                        throw new WireFormatException(
                            $"Bundled static data digest mismatch: expected {artifact.Digest}, computed {actual}.");
                    }
                    _staticData[actual] = val;
                    if (markTrusted) _trustedCatalog.Add(actual);
                    break;
                }

                case BundledArtifactKind.Snapshot:
                {
                    SnapshotEnvelope snap = WireCodec.DecodeSnapshot(artifact.PayloadBytes.Span);
                    if (snap.SnapshotDigest != artifact.Digest)
                    {
                        throw new WireFormatException(
                            $"Bundled snapshot digest mismatch: expected {artifact.Digest}, computed {snap.SnapshotDigest}.");
                    }
                    _snapshots[snap.SnapshotDigest] = snap;
                    break;
                }

                default:
                    throw new WireFormatException($"Unknown BundledArtifactKind {(byte)artifact.Kind}.");
            }
        }
    }

    public bool TryResolveLogicComponent(
        Sha256Digest digest,
        out ReadOnlyMemory<byte> componentBytes,
        out LifecycleFailure? failure)
    {
        if (EnforceTrustedCatalog && !_trustedCatalog.Contains(digest))
        {
            componentBytes = default;
            failure = new LifecycleFailure("UntrustedLogicDigest", $"Logic digest {digest} is not in the trusted catalog.");
            return false;
        }

        if (!_components.TryGetValue(digest, out componentBytes))
        {
            failure = new LifecycleFailure("MissingLogicArtifact", $"Logic component {digest} was not found.");
            return false;
        }

        failure = null;
        return true;
    }

    public bool TryResolveStaticData(
        Sha256Digest digest,
        out StructuredValue payload,
        out LifecycleFailure? failure)
    {
        if (EnforceTrustedCatalog && !_trustedCatalog.Contains(digest))
        {
            payload = StructuredValue.Empty;
            failure = new LifecycleFailure("UntrustedStaticDataDigest", $"Static data digest {digest} is not in the trusted catalog.");
            return false;
        }

        if (!_staticData.TryGetValue(digest, out StructuredValue? found))
        {
            payload = StructuredValue.Empty;
            failure = new LifecycleFailure("MissingStaticDataArtifact", $"Static data pack {digest} was not found.");
            return false;
        }

        payload = found;
        failure = null;
        return true;
    }

    public bool TryResolveSnapshot(
        Sha256Digest digest,
        out SnapshotEnvelope? snapshot,
        out LifecycleFailure? failure)
    {
        if (!_snapshots.TryGetValue(digest, out snapshot))
        {
            failure = new LifecycleFailure("MissingSnapshotArtifact", $"Snapshot {digest} was not found.");
            return false;
        }

        failure = null;
        return true;
    }
}
