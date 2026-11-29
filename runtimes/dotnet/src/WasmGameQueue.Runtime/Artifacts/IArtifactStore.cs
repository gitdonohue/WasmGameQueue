using WasmGameQueue.Protocol;

namespace WasmGameQueue.Runtime.Artifacts;

/// <summary>
/// Content-addressed artifact resolver and catalog policy verifier for WASM logic components,
/// static data packs, and checkpoint snapshots.
/// </summary>
public interface IArtifactStore
{
    bool TryResolveLogicComponent(
        Sha256Digest digest,
        out ReadOnlyMemory<byte> componentBytes,
        out LifecycleFailure? failure);

    bool TryResolveStaticData(
        Sha256Digest digest,
        out StructuredValue payload,
        out LifecycleFailure? failure);

    bool TryResolveSnapshot(
        Sha256Digest digest,
        out SnapshotEnvelope? snapshot,
        out LifecycleFailure? failure);

    void StoreSnapshot(SnapshotEnvelope snapshot);
}
